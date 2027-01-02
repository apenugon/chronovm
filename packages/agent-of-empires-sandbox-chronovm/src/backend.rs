// ChronoVM-backed implementation of agent-of-empires' `SandboxBackend`
// contract plus the full async Edge lifecycle (create / exec / checkpoint /
// fork / sleep / wake / destroy).
use std::collections::BTreeMap;
use std::sync::Mutex;

use reqwest::{Client, Method};
use serde::Serialize;

use crate::client::{
    build_wrapped_command, decode_base64_lenient, encode_base64, extract_exit_code,
    render_command_line, shell_quote, valid_env_key, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DEFAULT_BASE_URL, DEFAULT_SANDBOX_PREFIX, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_MEM_MIB, EXIT_SENTINEL_PREFIX, CMD_DONE_PREFIX, UNKNOWN_EXIT_CODE,
};
use crate::error::ChronoVmError;
use crate::types::{ExecOutput, PreparedLaunch, ResolvedLaunch, SandboxBackend};

/// ChronoVM-backed AoE `SandboxBackend`.
///
/// [`SandboxBackend::prepare`] validates and normalizes a launch into a
/// deterministic [`PreparedLaunch`] whose env carries the ChronoVM
/// configuration variables. The async lifecycle methods
/// ([`create_sandbox`](Self::create_sandbox), [`exec`](Self::exec),
/// [`run_launch`](Self::run_launch), file transfer, [`checkpoint`](Self::checkpoint),
/// [`fork`](Self::fork), [`sleep`](Self::sleep), [`wake`](Self::wake),
/// [`destroy`](Self::destroy)) talk to the ChronoVM Edge REST API.
pub struct ChronoVmSandboxBackend {
    cfg: ChronoVmConfig,
    client: Client,
    /// The lazily provisioned VM used by [`run_launch`](Self::run_launch)
    /// and the `destroy_active` cleanup path.
    active: Mutex<Option<String>>,
}

impl ChronoVmSandboxBackend {
    /// Build a backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, ChronoVmError> {
        let client = Client::builder()
            .user_agent(concat!(
                "agent-of-empires-sandbox-chronovm/",
                env!("CARGO_PKG_VERSION")
            ))
            // The mock test harness answers one request per connection
            // (`Connection: close`), and ChronoVM Edge calls are short-lived
            // request/response pairs — disable pooling so every call gets a
            // fresh connection deterministically.
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ChronoVmError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            active: Mutex::new(None),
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

    /// The active sandbox id, if one was provisioned lazily.
    #[must_use]
    pub fn active_sandbox_id(&self) -> Option<String> {
        // `lock().unwrap()` cannot panic: no thread in this crate ever poisons
        // the mutex while holding it (no user code runs inside the critical
        // section). `unwrap_or_else` keeps the panic path unreachable without
        // `unsafe`.
        self.active.lock().unwrap_or_else(|e| e.into_inner()).clone()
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
        req: &CreateSandboxRequest,
    ) -> Result<String, ChronoVmError> {
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            req,
            "create sandbox",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(ChronoVmError::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Ensure an active VM exists and return its id, provisioning one lazily
    /// on first use.
    async fn ensure_sandbox(&self) -> Result<String, ChronoVmError> {
        if let Some(id) = self.active_sandbox_id() {
            return Ok(id);
        }
        let req = CreateSandboxRequest {
            template: self.cfg.template.clone(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let id = self.create_sandbox(&req).await?;
        {
            let mut guard = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *guard = Some(id.clone());
        }
        Ok(id)
    }

    /// Run an exec call against `sandbox_id` and normalize the response.
    async fn exec_on(
        &self,
        sandbox_id: &str,
        command: &str,
        env: &BTreeMap<String, String>,
    ) -> Result<ExecOutput, ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/exec");
        let wrapped = build_wrapped_command(command, env);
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

        // Precedence: __AOE_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };

        Ok(ExecOutput {
            stdout: clean_stdout,
            stderr: resp.raw_stderr(),
            exit_code,
            sandbox_id: sandbox_id.to_string(),
        })
    }

    /// Execute a shell command inside a specific sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec(
        &self,
        sandbox_id: &str,
        command: &str,
        cwd: Option<&str>,
        env: &BTreeMap<String, String>,
    ) -> Result<ExecOutput, ChronoVmError> {
        let mut full_env = env.clone();
        if let Some(dir) = cwd {
            full_env.insert("PWD".to_string(), dir.to_string());
        }
        let command_line = if let Some(dir) = cwd {
            format!("cd {} && {}", shell_quote(dir), command)
        } else {
            command.to_string()
        };
        self.exec_on(sandbox_id, &command_line, &full_env).await
    }

    /// Lazy-provision (or reuse) an active VM, execute `launch.program` with
    /// `launch.args` / `launch.cwd` / `launch.env`, and return the output.
    ///
    /// # Errors
    ///
    /// Propagates provisioning, HTTP and decode errors.
    pub async fn run_launch(
        &self,
        launch: &ResolvedLaunch,
    ) -> Result<ExecOutput, ChronoVmError> {
        let sandbox_id = self.ensure_sandbox().await?;
        let command_line = render_command_line(&launch.program, &launch.args);
        self.exec(
            &sandbox_id,
            &command_line,
            Some(&launch.cwd.to_string_lossy()),
            &launch.env,
        )
        .await
    }

    /// Write bytes to a file inside a sandbox. The payload is base64-encoded
    /// on the wire (guest stdout strips raw `\t` and non-ASCII bytes), and the
    /// write is verified by reading the file back and comparing bytes.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors, or reports a mismatch when the read-back
    /// payload differs from what was written.
    pub async fn write_file(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &[u8],
    ) -> Result<(), ChronoVmError> {
        let encoded = encode_base64(content);
        let script = format!(
            "printf '%s' {} | base64 -d > {}",
            shell_quote(&encoded),
            shell_quote(path)
        );
        let out = self
            .exec_on(sandbox_id, &script, &BTreeMap::new())
            .await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::Remote {
                operation: "write_file",
                message: format!(
                    "write exit {}: {}",
                    out.exit_code,
                    out.stderr.trim()
                ),
            });
        }
        // Verify round-trip: read back and compare.
        let read_back = self.read_file(sandbox_id, path).await?;
        if read_back != content {
            return Err(ChronoVmError::Remote {
                operation: "write_file",
                message: "read-back mismatch after write".to_string(),
            });
        }
        Ok(())
    }

    /// Read a file from a sandbox as raw bytes. The guest emits base64 (lossless
    /// for tabs, NULs and non-ASCII) which is decoded here.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors, or reports a decode failure when the
    /// guest payload is not valid base64.
    pub async fn read_file(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, ChronoVmError> {
        let script = format!("base64 {}", shell_quote(path));
        let out = self
            .exec_on(sandbox_id, &script, &BTreeMap::new())
            .await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::Remote {
                operation: "read_file",
                message: format!(
                    "read exit {}: {}",
                    out.exit_code,
                    out.stderr.trim()
                ),
            });
        }
        decode_base64_lenient(&out.stdout).ok_or(ChronoVmError::Decode {
            operation: "read_file",
            message: "guest payload is not valid base64".to_string(),
        })
    }

    /// Read a file from a sandbox as UTF-8.
    ///
    /// # Errors
    ///
    /// Propagates [`read_file`](Self::read_file) errors, or reports a UTF-8
    /// decode failure.
    pub async fn read_file_str(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<String, ChronoVmError> {
        let bytes = self.read_file(sandbox_id, path).await?;
        String::from_utf8(bytes).map_err(|e| ChronoVmError::Decode {
            operation: "read_file",
            message: format!("utf-8: {e}"),
        })
    }

    /// Write a UTF-8 string to a file inside a sandbox.
    ///
    /// # Errors
    ///
    /// Propagates [`write_file`](Self::write_file) errors.
    pub async fn write_file_str(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &str,
    ) -> Result<(), ChronoVmError> {
        self.write_file(sandbox_id, path, content.as_bytes()).await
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
    pub async fn fork(
        &self,
        checkpoint_id: &str,
        vcpus: Option<u32>,
        mem_mib: Option<u32>,
    ) -> Result<String, ChronoVmError> {
        let req = CreateSandboxRequest {
            template: checkpoint_id.to_string(),
            vcpus: vcpus.unwrap_or(self.cfg.vcpus),
            mem_mib: mem_mib.unwrap_or(self.cfg.mem_mib),
        };
        self.create_sandbox(&req).await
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

    /// Destroy a sandbox by id. `404` is treated as idempotent success. If the
    /// destroyed id matches the lazily tracked active sandbox, the tracked id
    /// is cleared.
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
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if guard.as_deref() == Some(sandbox_id) {
                *guard = None;
            }
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(ChronoVmError::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }

    /// Destroy the lazily provisioned active sandbox, if any.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::NoActiveSandbox`] when none was provisioned;
    /// otherwise propagates [`destroy`](Self::destroy) errors.
    pub async fn destroy_active(&self) -> Result<(), ChronoVmError> {
        let id = self
            .active_sandbox_id()
            .ok_or(ChronoVmError::NoActiveSandbox)?;
        self.destroy(&id).await
    }
}

impl SandboxBackend for ChronoVmSandboxBackend {
    fn name(&self) -> &'static str {
        "chronovm"
    }

    fn prepare(&self, launch: &ResolvedLaunch) -> Result<PreparedLaunch, ChronoVmError> {
        if launch.program.as_os_str().is_empty() {
            return Err(ChronoVmError::InvalidLaunch(
                "program path is empty".to_string(),
            ));
        }

        // Deterministic ChronoVM configuration injected into the launch env.
        // User env vars are preserved; ChronoVM keys win on collision so the
        // remote contract is never silently overridden by user data.
        let mut env: BTreeMap<String, String> = launch.env.clone();
        env.insert("CHRONOVM_BASE_URL".to_string(), self.base());
        env.insert(
            "CHRONOVM_TEMPLATE".to_string(),
            self.cfg.template.clone(),
        );
        env.insert(
            "CHRONOVM_VCPUS".to_string(),
            self.cfg.vcpus.to_string(),
        );
        env.insert(
            "CHRONOVM_MEM_MIB".to_string(),
            self.cfg.mem_mib.to_string(),
        );
        env.insert(
            "CHRONOVM_REMOTE_CWD".to_string(),
            launch.cwd.to_string_lossy().to_string(),
        );
        env.insert(
            "CHRONOVM_SANDBOX_PREFIX".to_string(),
            DEFAULT_SANDBOX_PREFIX.to_string(),
        );

        // Validate that every env key survives shell rendering; reject
        // malformed keys rather than silently dropping them.
        for key in env.keys() {
            if !valid_env_key(key) {
                return Err(ChronoVmError::InvalidLaunch(format!(
                    "env key {key:?} is not a valid POSIX identifier"
                )));
            }
        }

        Ok(PreparedLaunch {
            program: launch.program.clone(),
            args: launch.args.clone(),
            cwd: launch.cwd.clone(),
            env,
        })
    }
}

// Re-exported for the convenience of downstream callers mirroring AoE's
// `src/plugin/launch.rs` surface.
#[must_use]
pub fn default_config(api_key: impl Into<String>) -> ChronoVmConfig {
    ChronoVmConfig::new(DEFAULT_BASE_URL, api_key)
}

/// Shared defaults, exposed for tests and documentation.
#[must_use]
pub fn defaults() -> (&'static str, u32, u32, &'static str) {
    (DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_MEM_MIB, DEFAULT_SANDBOX_PREFIX)
}

/// Exit-code constant re-export so callers can compare without importing the
/// client module.
pub const DEFAULT_EXIT_CODE: i32 = UNKNOWN_EXIT_CODE;