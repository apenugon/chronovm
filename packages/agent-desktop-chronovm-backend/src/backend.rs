// ChronoVM-backed desktop agent backend: create desktop microVMs, perform
// actions, file I/O with base64 wire, plus the full checkpoint / fork /
// sleep / wake / destroy lifecycle.

use reqwest::{Client, Method};
use serde::Serialize;

use crate::client::{
    build_wrapped_command, decode_base64_lenient, encode_base64, extract_exit_code, shell_quote,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, CMD_DONE_PREFIX,
    EXIT_SENTINEL_PREFIX,
};
use crate::desktop::{ActionResult, DesktopAction, DesktopSessionInfo};
use crate::error::ChronoVmError;

/// ChronoVM-backed desktop agent backend.
///
/// Owns a single lazily-provisioned KVM microVM and exposes the full
/// `vercel-labs/agent-desktop` action surface: `perform`, `write_file`,
/// `read_file`, `checkpoint`, `fork_desktop`, `sleep`, `wake`, `destroy`.
///
/// The active sandbox id is cached in a `Mutex<Option<String>>` so concurrent
/// callers share the same VM.
pub struct ChronoVmDesktopBackend {
    cfg: ChronoVmConfig,
    client: Client,
    active: std::sync::Mutex<Option<String>>,
}

impl ChronoVmDesktopBackend {
    /// Build a backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, ChronoVmError> {
        let client = Client::builder()
            .user_agent(concat!(
                "agent-desktop-chronovm-backend/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ChronoVmError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            active: std::sync::Mutex::new(None),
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

    /// Accessor for the cached active sandbox id, if any.
    #[must_use]
    pub fn active_sandbox_id(&self) -> Option<String> {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Return the current config (for tests and diagnostics).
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

    /// Create a new desktop sandbox from the configured template.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing sandbox id as
    /// [`ChronoVmError::Decode`].
    pub async fn create_sandbox(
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

    /// Boot a `desktop-agent` KVM microVM and return its id. This is the
    /// primary entry point for the agent-desktop surface.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn create_desktop(&self) -> Result<String, ChronoVmError> {
        self.create_sandbox(&self.cfg.template, self.cfg.vcpus, self.cfg.mem_mib)
            .await
    }

    /// Ensure an active VM exists and return its id, provisioning one lazily
    /// on first use. Concurrent callers share the cached id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the create call.
    pub async fn ensure_sandbox(&self) -> Result<String, ChronoVmError> {
        if let Some(id) = self.active_sandbox_id() {
            return Ok(id);
        }
        let id = self.create_desktop().await?;
        let raced_existing = {
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard.as_ref() {
                Some(existing.clone())
            } else {
                *guard = Some(id.clone());
                None
            }
        };
        if let Some(existing) = raced_existing {
            // Destroy the duplicate we just created to avoid leaks.
            let _ = self.destroy(&id).await;
            return Ok(existing);
        }
        Ok(id)
    }

    /// Run an exec call against `sandbox_id` and normalize the response.
    async fn exec_on(
        &self,
        sandbox_id: &str,
        command: &str,
    ) -> Result<ActionResult, ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/exec");
        let wrapped = build_wrapped_command(command);
        let body = crate::client::ExecRequestPayload { command: &wrapped };
        let resp: crate::client::ExecResponse = Self::send_json(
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

        // Precedence: __AD_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };

        Ok(ActionResult {
            stdout: clean_stdout,
            stderr: resp.raw_stderr(),
            exit_code,
            bytes: None,
        })
    }

    /// Perform a desktop action inside a specific sandbox.
    ///
    /// Every argument, URL, path, and command is safely shell-quoted before
    /// being sent to the microVM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn perform(
        &self,
        sandbox_id: &str,
        action: &DesktopAction,
    ) -> Result<ActionResult, ChronoVmError> {
        match action {
            DesktopAction::OpenUrl(url) => {
                // Use xdg-open or the default browser handler.
                let cmd = format!("xdg-open {}", shell_quote(url));
                self.exec_on(sandbox_id, &cmd).await
            }
            DesktopAction::LaunchApp { program, args } => {
                let mut parts = Vec::with_capacity(args.len() + 1);
                parts.push(shell_quote(program));
                for arg in args {
                    parts.push(shell_quote(arg));
                }
                let cmd = parts.join(" ");
                self.exec_on(sandbox_id, &cmd).await
            }
            DesktopAction::RunCommand { command, cwd } => {
                let cmd = if let Some(cwd) = cwd {
                    format!("cd {} && {}", shell_quote(cwd), command)
                } else {
                    command.clone()
                };
                self.exec_on(sandbox_id, &cmd).await
            }
            DesktopAction::CaptureScreen { path } => {
                // Use scrot, imagemagick import, or similar.
                let cmd = format!(
                    "mkdir -p \"$(dirname {})\" && scrot {}",
                    shell_quote(path),
                    shell_quote(path)
                );
                self.exec_on(sandbox_id, &cmd).await
            }
            DesktopAction::ReadFile(path) => {
                self.read_file(sandbox_id, path).await.map(|bytes| ActionResult {
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: 0,
                    bytes: Some(bytes),
                })
            }
            DesktopAction::WriteFile { path, content } => {
                // Decode content as base64 or use raw bytes.
                let bytes = decode_base64_lenient(content)
                    .unwrap_or_else(|| content.as_bytes().to_vec());
                self.write_file(sandbox_id, path, &bytes).await?;
                Ok(ActionResult {
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: 0,
                    bytes: None,
                })
            }
        }
    }

    /// Write bytes to a file inside a sandbox. The payload is base64-encoded
    /// on the wire (guest stdout strips raw `\t` and non-ASCII bytes), and
    /// the parent directory is created with `mkdir -p "$(dirname ...)"`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports non-zero exit codes as
    /// [`ChronoVmError::FileIo`].
    pub async fn write_file(
        &self,
        sandbox_id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), ChronoVmError> {
        let encoded = encode_base64(bytes);
        let script = format!(
            "mkdir -p \"$(dirname {})\" && printf '%s' {} | base64 -d > {}",
            shell_quote(path),
            shell_quote(&encoded),
            shell_quote(path)
        );
        let out = self.exec_on(sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::FileIo {
                operation: "write",
                sandbox_id: sandbox_id.to_string(),
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        Ok(())
    }

    /// Read a file from a sandbox as raw bytes. The guest emits base64
    /// (lossless for tabs, NULs and non-ASCII) which is decoded here.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a decode failure when the
    /// guest payload is not valid base64.
    pub async fn read_file(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, ChronoVmError> {
        let script = format!("base64 {}", shell_quote(path));
        let out = self.exec_on(sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::FileIo {
                operation: "read",
                sandbox_id: sandbox_id.to_string(),
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        decode_base64_lenient(&out.stdout).ok_or(ChronoVmError::Decode {
            operation: "read_file",
            message: "guest payload is not valid base64".to_string(),
        })
    }

    /// Take a Merkle copy-on-write checkpoint of a sandbox and return its id.
    /// Posts to the SINGULAR `/checkpoint` path with body `{}` and parses
    /// `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`ChronoVmError::Decode`].
    pub async fn checkpoint(&self, sandbox_id: &str) -> Result<String, ChronoVmError> {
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
    pub async fn fork_desktop(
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
    pub async fn sleep(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a hibernated sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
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

    /// Destroy the currently-active sandbox (if any) and clear the cache.
    /// Returns `Ok(true)` if a sandbox was destroyed, `Ok(false)` if the
    /// cache was already empty.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP errors from the destroy call.
    pub async fn destroy_active(&self) -> Result<bool, ChronoVmError> {
        let id = {
            let mut guard = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        match id {
            Some(id) => {
                self.destroy(&id).await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

/// Convenience: build a [`DesktopSessionInfo`] from a sandbox id and config.
#[must_use]
pub fn session_info_from(backend: &ChronoVmDesktopBackend, sandbox_id: &str) -> DesktopSessionInfo {
    DesktopSessionInfo {
        sandbox_id: sandbox_id.to_string(),
        template: backend.config().template.clone(),
        vcpus: backend.config().vcpus,
        mem_mib: backend.config().mem_mib,
    }
}