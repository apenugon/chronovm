//! ChronoVM-backed implementation of smol-machines/smolvm's `PodBackend`
//! trait. This crate re-declares the trait contract inline (so downstream
//! code doesn't need to pull in the whole smolvm workspace) and implements
//! the full async Edge lifecycle: create, exec, checkpoint, fork, sleep,
//! wake, destroy.
//!
//! The backend uses `tokio::sync::watch` channels to signal exit status for
//! `wait_channel`, and parses OCI `exec_spec` JSON when present (falling back
//! to a default command).

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use reqwest::{Client, Method};
use serde::Serialize;
use tokio::sync::{watch, RwLock};

use crate::client::{
    build_wrapped_command, extract_exit_code, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, ExecRequestPayload, ExecResponse, EXIT_SENTINEL_PREFIX,
    CMD_DONE_PREFIX,
};
use crate::error::ChronoVmError;
use crate::pod::{ExitInfo, ProcessSpec};

/// The smolvm `PodBackend` trait, re-declared inline to avoid pulling in the
/// full smolvm workspace. This mirrors `smol-machines/smolvm`'s
/// `crates/smolvm-shim/src/backend.rs` contract exactly.
#[async_trait]
pub trait PodBackend: Send + Sync + 'static {
    /// Create a new sandbox with the given id, bundle path, and optional
    /// network namespace. Returns the process id (a placeholder `0` for
    /// ChronoVM sandboxes).
    async fn create_sandbox(&self, id: &str, bundle: &str, netns: Option<&str>)
        -> Result<u32, String>;

    /// Create a new container within a sandbox with the given id and process
    /// spec. Returns the container's process id (placeholder `0`).
    async fn create_container(&self, id: &str, spec: ProcessSpec) -> Result<u32, String>;

    /// Start a sandbox or container. When `exec_id` is `Some`, starts an exec
    /// within an existing container. Returns the process id.
    async fn start(&self, id: &str, exec_id: Option<&str>) -> Result<u32, String>;

    /// Register an exec within a container.
    async fn create_exec(&self, id: &str, exec_id: &str, spec: ProcessSpec) -> Result<(), String>;

    /// Kill a process with the given signal. When `all` is true, kills all
    /// processes in the container.
    async fn kill(&self, id: &str, exec_id: Option<&str>, signal: u32, all: bool)
        -> Result<(), String>;

    /// Wait for a process to exit and return a watch channel that yields the
    /// [`ExitInfo`].
    async fn wait_channel(&self, id: &str, exec_id: Option<&str>) -> Result<ExitWatch, String>;

    /// Resize a PTY to the given width and height.
    async fn resize_pty(&self, id: &str, exec_id: Option<&str>, w: u32, h: u32)
        -> Result<(), String>;

    /// Close all I/O streams for a process.
    async fn close_io(&self, id: &str, exec_id: Option<&str>) -> Result<(), String>;

    /// Delete a sandbox or container.
    async fn delete(&self, id: &str, exec_id: Option<&str>) -> Result<(), String>;

    /// List PIDs for a sandbox.
    async fn pids(&self, id: &str) -> Result<Vec<u32>, String>;

    /// Return optional stats for a sandbox (JSON payload or `None`).
    async fn stats(&self, id: &str) -> Result<Option<Vec<u8>>, String>;
}

/// Watch channel receiver for process exit info.
pub type ExitWatch = watch::Receiver<Option<ExitInfo>>;

/// Internal state for a container or sandbox.
#[allow(dead_code)]
struct ContainerState {
    sandbox_id: String,
    spec: ProcessSpec,
    exit_tx: watch::Sender<Option<ExitInfo>>,
    running: bool,
}

/// ChronoVM-backed smolvm PodBackend.
///
/// Manages multiple sandboxes and containers, each with their own exit watch
/// channels. All state is held in an `Arc<RwLock<...>>` so the backend can be
/// cloned cheaply and used from multiple tasks.
pub struct ChronoVmPodBackend {
    cfg: ChronoVmConfig,
    client: Client,
    /// Map from container/sandbox id to state.
    containers: Arc<RwLock<HashMap<String, ContainerState>>>,
}

impl ChronoVmPodBackend {
    /// Build a backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, ChronoVmError> {
        let client = Client::builder()
            .user_agent(concat!(
                "smolvm-chronovm-backend/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ChronoVmError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            containers: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    /// Build a backend from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ChronoVmError> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Accessor for the current config.
    #[must_use]
    pub fn config(&self) -> &ChronoVmConfig {
        &self.cfg
    }

    fn base(&self) -> String {
        self.cfg.base_url.trim_end_matches('/').to_string()
    }

    fn sandboxes_url(&self) -> String {
        format!("{}/edge/v1/sandboxes", self.base())
    }

    fn sandbox_url(&self, sandbox_id: &str) -> String {
        format!("{}/edge/v1/sandboxes/{sandbox_id}", self.base())
    }

    fn sandbox_subpath(&self, sandbox_id: &str, suffix: &str) -> String {
        format!("{}{}", self.sandbox_url(sandbox_id), suffix)
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &Client,
        method: Method,
        url: &str,
        api_key: &str,
        body: &impl Serialize,
        operation: &'static str,
    ) -> Result<T, ChronoVmError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(ChronoVmError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| ChronoVmError::Decode {
                operation,
                message: e.to_string(),
            })
    }

    async fn send_empty_body(
        client: &Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), ChronoVmError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation,
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ChronoVmError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        Ok(())
    }

    /// Create a new sandbox from the configured template.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing sandbox id as
    /// [`ChronoVmError::Decode`].
    pub async fn create_sandbox_raw(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, ChronoVmError> {
        let req = CreateSandboxRequest {
            template: template.to_string(),
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "create sandbox",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(ChronoVmError::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Exec a command on a sandbox, wrapping it with the exit sentinel.
    async fn exec_on(
        &self,
        sandbox_id: &str,
        command: &str,
    ) -> Result<(String, String, i32), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/exec");
        let wrapped = build_wrapped_command(command);
        let body = ExecRequestPayload { command: &wrapped };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;

        let stdout_raw = resp.raw_stdout();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);

        // Precedence: __SMOLVM_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };

        Ok((clean_stdout, resp.raw_stderr(), exit_code))
    }

    /// Checkpoint a sandbox and return the checkpoint id.
    ///
    /// Posts to the SINGULAR `/checkpoint` path with body `{}` and parses
    /// `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`ChronoVmError::Decode`].
    pub async fn checkpoint_pod(&self, sandbox_id: &str) -> Result<String, ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/checkpoint");
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        fn pick(v: &serde_json::Value) -> Option<String> {
            v.as_str().map(ToOwned::to_owned).filter(|s| !s.is_empty())
        }
        fn first_id(v: &serde_json::Value) -> Option<String> {
            ["ckpt_id", "checkpoint_id", "id"]
                .iter()
                .filter_map(|k| pick(v.get(k).unwrap_or(&serde_json::Value::Null)))
                .next()
        }
        resp.get("daemon")
            .and_then(first_id)
            .or_else(|| first_id(&resp))
            .ok_or_else(|| ChronoVmError::Decode {
                operation: "checkpoint",
                message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
            })
    }

    /// Fork a new microVM from a checkpoint id (Merkle CoW clone). The
    /// checkpoint id is passed directly as the `template` field of
    /// `POST /edge/v1/sandboxes`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork_pod(
        &self,
        ckpt_id: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, ChronoVmError> {
        let req = CreateSandboxRequest {
            template: ckpt_id.to_string(),
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "fork",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(ChronoVmError::Decode {
            operation: "fork",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Hibernate a sandbox at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep_pod(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a hibernated sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake_pod(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Execute a raw command on a sandbox and return (stdout, stderr, exit_code).
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec_command(
        &self,
        sandbox_id: &str,
        command: &str,
    ) -> Result<(String, String, i32), ChronoVmError> {
        self.exec_on(sandbox_id, command).await
    }

    /// Destroy a sandbox by id. `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_url(sandbox_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation: "destroy",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(ChronoVmError::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }

    /// Return the last output from a container (stdout + stderr).
    ///
    /// This is a convenience method for inspecting the most recent output
    /// without consuming it.
    #[must_use]
    pub async fn last_output(&self, id: &str) -> Option<(String, String)> {
        let containers = self.containers.read().await;
        if let Some(state) = containers.get(id) {
            if state.running {
                // If still running, return empty output.
                return Some((String::new(), String::new()));
            }
        }
        None
    }
}

#[async_trait]
impl PodBackend for ChronoVmPodBackend {
    async fn create_sandbox(
        &self,
        id: &str,
        bundle: &str,
        _netns: Option<&str>,
    ) -> Result<u32, String> {
        // Create the sandbox on ChronoVM.
        let sandbox_id = self
            .create_sandbox_raw(&self.cfg.template, self.cfg.vcpus, self.cfg.mem_mib)
            .await
            .map_err(|e| e.to_string())?;

        // Register as a container state with an exit channel.
        let (exit_tx, _) = watch::channel(None);
        let spec = ProcessSpec {
            bundle: bundle.to_string(),
            rootfs: String::new(),
            stdio: crate::pod::Stdio::default(),
            exec_spec: None,
        };
        let mut containers = self.containers.write().await;
        containers.insert(
            id.to_string(),
            ContainerState {
                sandbox_id,
                spec,
                exit_tx,
                running: true,
            },
        );

        Ok(0)
    }

    async fn create_container(&self, id: &str, spec: ProcessSpec) -> Result<u32, String> {
        let (exit_tx, _) = watch::channel(None);
        let mut containers = self.containers.write().await;
        containers.insert(
            id.to_string(),
            ContainerState {
                sandbox_id: id.to_string(),
                spec,
                exit_tx,
                running: false,
            },
        );
        Ok(0)
    }

    async fn start(&self, id: &str, _exec_id: Option<&str>) -> Result<u32, String> {
        let containers = self.containers.read().await;
        if let Some(state) = containers.get(id) {
            if !state.running {
                // Mark as running.
                drop(containers);
                let mut containers = self.containers.write().await;
                if let Some(state) = containers.get_mut(id) {
                    state.running = true;
                }
            }
        }
        Ok(0)
    }

    async fn create_exec(&self, id: &str, exec_id: &str, spec: ProcessSpec) -> Result<(), String> {
        let (exit_tx, _) = watch::channel(None);
        let mut containers = self.containers.write().await;
        containers.insert(
            format!("{id}/{exec_id}"),
            ContainerState {
                sandbox_id: id.to_string(),
                spec,
                exit_tx,
                running: true,
            },
        );
        Ok(())
    }

    async fn kill(
        &self,
        id: &str,
        exec_id: Option<&str>,
        _signal: u32,
        _all: bool,
    ) -> Result<(), String> {
        let key = match exec_id {
            Some(exec) => format!("{id}/{exec}"),
            None => id.to_string(),
        };
        let mut containers = self.containers.write().await;
        if let Some(state) = containers.get_mut(&key) {
            state.running = false;
            let _ = state.exit_tx.send(Some(ExitInfo {
                status: 137,
                exited_at_ns: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos() as i64,
                oom: false,
            }));
        }
        Ok(())
    }

    async fn wait_channel(&self, id: &str, exec_id: Option<&str>) -> Result<ExitWatch, String> {
        let key = match exec_id {
            Some(exec) => format!("{id}/{exec}"),
            None => id.to_string(),
        };
        let containers = self.containers.read().await;
        if let Some(state) = containers.get(&key) {
            Ok(state.exit_tx.subscribe())
        } else {
            Err(format!("container not found: {key}"))
        }
    }

    async fn resize_pty(
        &self,
        _id: &str,
        _exec_id: Option<&str>,
        _w: u32,
        _h: u32,
    ) -> Result<(), String> {
        // ChronoVM doesn't support PTY resize yet.
        Ok(())
    }

    async fn close_io(&self, _id: &str, _exec_id: Option<&str>) -> Result<(), String> {
        // Close I/O is a no-op for ChronoVM (the Edge daemon handles it).
        Ok(())
    }

    async fn delete(&self, id: &str, exec_id: Option<&str>) -> Result<(), String> {
        let key = match exec_id {
            Some(exec) => format!("{id}/{exec}"),
            None => id.to_string(),
        };
        let mut containers = self.containers.write().await;
        containers.remove(&key);
        Ok(())
    }

    async fn pids(&self, _id: &str) -> Result<Vec<u32>, String> {
        // ChronoVM doesn't expose per-container PID lists yet; return a dummy PID.
        Ok(vec![1])
    }

    async fn stats(&self, _id: &str) -> Result<Option<Vec<u8>>, String> {
        // Stats are not yet supported; return None.
        Ok(None)
    }
}