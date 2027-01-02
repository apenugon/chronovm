// ChronoVM-backed Nasiko sandbox manager: lazy-provision + reuse, exec with
// shell-quoting, file I/O with base64 wire, plus the full checkpoint / fork /
// sleep / wake / destroy lifecycle.

use std::sync::Mutex;

use reqwest::{Client, Method};
use serde::Serialize;
use tracing::{debug, info, warn};

use crate::client::{
    build_list_dir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_exit_code,
    format_dir_listing, format_line_range, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, CMD_DONE_PREFIX, EXIT_SENTINEL_PREFIX,
};
use crate::error::ChronoVmError;
use crate::sandbox::ExecResult;
use crate::workspace::{resolve, to_relative};

/// ChronoVM-backed Nasiko sandbox manager.
///
/// Owns a single lazily-provisioned KVM microVM and exposes the full
/// `Sandbox` surface: `read_file`, `read_file_raw`, `write_file`, `list_dir`,
/// `exec`, plus ChronoVM superpowers: `checkpoint`, `fork_from_checkpoint`,
/// `sleep`, `wake`, `destroy`.
///
/// The active sandbox id is cached in a `Mutex<Option<String>>` so concurrent
/// callers share the same VM. [`destroy_active`] clears the cache and destroys
/// the VM in one shot.
pub struct ChronoVmSandboxManager {
    cfg: ChronoVmConfig,
    client: Client,
    active: Mutex<Option<String>>,
}

impl ChronoVmSandboxManager {
    /// Build a manager with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, ChronoVmError> {
        let client = Client::builder()
            .user_agent(concat!(
                "nasiko-chronovm-sandbox/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ChronoVmError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            active: Mutex::new(None),
        })
    }

    /// Build a manager from environment variables.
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

    /// Create a new sandbox from the configured template.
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
        info!("provisioning ChronoVM sandbox lazily");
        let id = self
            .create_sandbox(&self.cfg.template, self.cfg.vcpus, self.cfg.mem_mib)
            .await?;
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
            warn!("duplicate sandbox created, destroying {}", &id);
            let _ = self.destroy(&id).await;
            return Ok(existing);
        }
        Ok(id)
    }

    /// Run an exec call against `sandbox_id` and normalize the response.
    async fn exec_raw(&self, sandbox_id: &str, command: &str) -> Result<ExecResult, ChronoVmError> {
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

        // Precedence: __NASIKO_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };

        Ok(ExecResult {
            stdout: clean_stdout,
            stderr: resp.raw_stderr(),
            exit_code,
        })
    }

    /// Execute a shell command inside the active sandbox (provisioning one
    /// lazily if needed).
    ///
    /// # Errors
    ///
    /// Propagates provisioning, HTTP/decode errors.
    pub async fn exec(&self, command: &str) -> Result<ExecResult, ChronoVmError> {
        let sandbox_id = self.ensure_sandbox().await?;
        self.exec_raw(&sandbox_id, command).await
    }

    /// Write bytes to a file inside the active sandbox. The payload is
    /// base64-encoded on the wire (guest stdout strips raw `\t` and non-ASCII
    /// bytes), and the parent directory is created with
    /// `mkdir -p "$(dirname ...)"`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports non-zero exit codes as
    /// [`ChronoVmError::FileIo`].
    pub async fn write_file_bytes(
        &self,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), ChronoVmError> {
        let sandbox_id = self.ensure_sandbox().await?;
        let encoded = encode_base64(bytes);
        let script = build_write_file_script(path, &encoded);
        let out = self.exec_raw(&sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::FileIo {
                operation: "write",
                sandbox_id,
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        Ok(())
    }

    /// Write a UTF-8 string to a file inside the active sandbox.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmError::FileIo`] on non-zero exit.
    pub async fn write_file_str(&self, path: &str, content: &str) -> Result<(), ChronoVmError> {
        self.write_file_bytes(path, content.as_bytes()).await
    }

    /// Read a file from the active sandbox as raw bytes. The guest emits
    /// base64 (lossless for tabs, NULs and non-ASCII) which is decoded here.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a decode failure when the
    /// guest payload is not valid base64.
    pub async fn read_file_bytes(&self, path: &str) -> Result<Vec<u8>, ChronoVmError> {
        let sandbox_id = self.ensure_sandbox().await?;
        let script = build_read_file_script(path);
        let out = self.exec_raw(&sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::FileIo {
                operation: "read",
                sandbox_id,
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        decode_base64_lenient(&out.stdout).ok_or(ChronoVmError::Decode {
            operation: "read_file",
            message: "guest payload is not valid base64".to_string(),
        })
    }

    /// Read a file from the active sandbox as a UTF-8 string.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmError::Decode`] on invalid UTF-8 or base64.
    pub async fn read_file_str(&self, path: &str) -> Result<String, ChronoVmError> {
        let bytes = self.read_file_bytes(path).await?;
        String::from_utf8(bytes).map_err(|e| ChronoVmError::Decode {
            operation: "read_file",
            message: format!("invalid UTF-8: {e}"),
        })
    }

    /// Read a file with an optional 1-based inclusive line range, returning
    /// the Nasiko display format `N: line`.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmError::InvalidRange`] on bad ranges.
    pub async fn read_file_range(
        &self,
        path: &str,
        range: Option<(usize, usize)>,
    ) -> Result<String, ChronoVmError> {
        let content = self.read_file_str(path).await?;
        match range {
            None => Ok(content),
            Some(r) => format_line_range(&content, r).map_err(|msg| {
                ChronoVmError::InvalidRange {
                    start: r.0,
                    end: r.1,
                    message: msg,
                }
            }),
        }
    }

    /// List directory contents recursively up to `depth` levels, returning
    /// relative paths (one per line, sorted).
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmError::FileIo`] on non-zero exit.
    pub async fn list_dir(&self, path: &str, depth: Option<usize>) -> Result<String, ChronoVmError> {
        let sandbox_id = self.ensure_sandbox().await?;
        let script = build_list_dir_script(path, depth);
        let out = self.exec_raw(&sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::FileIo {
                operation: "list_dir",
                sandbox_id,
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        Ok(format_dir_listing(&out.stdout))
    }

    /// Take a Merkle copy-on-write checkpoint of the active sandbox and
    /// return its id. Posts to the SINGULAR `/checkpoint` path with body
    /// `{}` and parses `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`ChronoVmError::Decode`].
    pub async fn checkpoint(&self) -> Result<String, ChronoVmError> {
        let sandbox_id = self.ensure_sandbox().await?;
        self.checkpoint_id(&sandbox_id).await
    }

    /// Take a checkpoint of a specific sandbox by id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`ChronoVmError::Decode`].
    pub async fn checkpoint_id(&self, sandbox_id: &str) -> Result<String, ChronoVmError> {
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
    pub async fn fork_from_checkpoint(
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

    /// Hibernate the active sandbox at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep(&self) -> Result<(), ChronoVmError> {
        let sandbox_id = self.ensure_sandbox().await?;
        self.sleep_id(&sandbox_id).await
    }

    /// Hibernate a specific sandbox by id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep_id(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the active sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake(&self) -> Result<(), ChronoVmError> {
        let sandbox_id = self.ensure_sandbox().await?;
        self.wake_id(&sandbox_id).await
    }

    /// Wake a specific sandbox by id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake_id(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Destroy the active sandbox by id. `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_url(sandbox_id);
        debug!("destroying sandbox {sandbox_id}");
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
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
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

    /// Resolve a relative path against the workspace root, rejecting
    /// traversal that escapes the root.
    #[must_use = "a resolved path should be used or inspected"]
    pub fn resolve_workspace_path(&self, path: &str) -> Result<String, ChronoVmError> {
        resolve(&self.cfg.workspace_dir, path)
    }

    /// Convert a resolved absolute path back to a relative path under the
    /// workspace root, for `list_dir` output.
    #[must_use]
    pub fn workspace_relative(&self, path: &str) -> Option<String> {
        to_relative(&self.cfg.workspace_dir, path)
    }

    /// Convenience accessor for the configured workspace root.
    #[must_use]
    pub fn workspace_dir(&self) -> &str {
        &self.cfg.workspace_dir
    }

    /// Render the full shell command that would be sent to the VM for a
    /// `list_dir` call, without quoting or execution. Exposed for tests and
    /// diagnostics.
    #[must_use]
    pub fn render_list_dir_command(&self, path: &str, depth: Option<usize>) -> String {
        build_list_dir_script(path, depth)
    }

    /// Render the full shell command that would be sent to the VM for a
    /// `write_file` call, without execution. Exposed for tests and diagnostics.
    #[must_use]
    pub fn render_write_file_command(&self, path: &str, content: &str) -> String {
        let encoded = encode_base64(content.as_bytes());
        build_write_file_script(path, &encoded)
    }

    /// Render the full shell command that would be sent to the VM for a
    /// `read_file` call, without execution. Exposed for tests and diagnostics.
    #[must_use]
    pub fn render_read_file_command(&self, path: &str) -> String {
        build_read_file_script(path)
    }

    /// Render the full shell command that would be sent to the VM for an
    /// `exec` call, without execution. Exposed for tests and diagnostics.
    #[must_use]
    pub fn render_exec_command(&self, command: &str, timeout_s: Option<u64>) -> String {
        let mut cmd = command.to_string();
        if let Some(secs) = timeout_s {
            cmd = format!("timeout {secs} {cmd}");
        }
        build_wrapped_command(&cmd)
    }
}

// Re-export so callers can use the default constants without reaching into
// `client` directly.
#[allow(unused_imports)]
use crate::client::{
    DEFAULT_MEM_MIB as _DEFAULT_MEM_MIB, DEFAULT_TEMPLATE as _DEFAULT_TEMPLATE,
    DEFAULT_VCPUS as _DEFAULT_VCPUS,
};

/// Convenience: render the full command line that would be sent to the VM
/// for a `list_dir` call on an arbitrary path, without execution.
#[must_use]
pub fn render_list_dir_for_path(path: &str, depth: Option<usize>) -> String {
    build_list_dir_script(path, depth)
}

/// Convenience: render the full command line that would be sent to the VM
/// for a `write_file` call on an arbitrary path, without execution.
#[must_use]
pub fn render_write_file_for_path(path: &str, content: &str) -> String {
    let encoded = encode_base64(content.as_bytes());
    build_write_file_script(path, &encoded)
}

/// Convenience: render the full command line that would be sent to the VM
/// for a `read_file` call on an arbitrary path, without execution.
#[must_use]
pub fn render_read_file_for_path(path: &str) -> String {
    build_read_file_script(path)
}