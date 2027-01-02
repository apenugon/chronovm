// ChronoVM-backed OpenInterpreter sandbox manager: lazy-provision + reuse,
// exec with env allowlist + shell-quoting, file I/O with base64 wire, plus
// the full checkpoint / fork / sleep / wake / destroy lifecycle.

use std::collections::BTreeMap;
use std::sync::Mutex;

use reqwest::{Client, Method};
use serde::Serialize;

use crate::client::{
    build_wrapped_command, decode_base64_lenient, encode_base64, extract_exit_code, shell_quote,
    valid_env_key, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, CMD_DONE_PREFIX,
    EXIT_SENTINEL_PREFIX,
};
use crate::error::ChronoVmError;
use crate::policy::{
    CommandSpec, NetworkAccess, SandboxExecResult, SandboxPolicy, SandboxSelection,
};

/// Map a [`SandboxPolicy`] to the ChronoVM Edge sandbox template that
/// enforces its selection variant. The mapping is intentionally conservative:
/// anything more restrictive than full-access uses the `read-only` template
/// (no writable roots, no network), and full-access uses `coding-agent`.
///
/// This is a pure function so it can be unit-tested without network.
#[must_use]
pub fn select_backend(policy: &SandboxPolicy) -> SandboxSelection {
    policy.selection
}

/// Map a [`SandboxSelection`] to the ChronoVM Edge template id used when
/// provisioning a new sandbox.
#[must_use]
pub fn template_for_selection(selection: SandboxSelection) -> &'static str {
    match selection {
        SandboxSelection::ChronoVmKvm | SandboxSelection::DangerFullAccess => "coding-agent",
        SandboxSelection::ReadOnly | SandboxSelection::WorkspaceWrite => "read-only",
    }
}

/// ChronoVM-backed OpenInterpreter sandbox manager.
///
/// Owns a single lazily-provisioned KVM microVM and exposes the full
/// `SandboxManager` surface: `execute`, `write_file`, `read_file`,
/// `checkpoint`, `fork`, `sleep`, `wake`, `destroy`, `destroy_active`.
///
/// The active sandbox id is cached in a `Mutex<Option<String>>` so concurrent
/// callers share the same VM. [`destroy_active`] clears the cache and
/// destroys the VM in one shot.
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
                "openinterpreter-chronovm-sandbox/",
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
        env: &BTreeMap<String, String>,
    ) -> Result<SandboxExecResult, ChronoVmError> {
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

        // Precedence: __OI_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };

        Ok(SandboxExecResult {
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
    ) -> Result<SandboxExecResult, ChronoVmError> {
        self.exec_on(sandbox_id, command, &BTreeMap::new()).await
    }

    /// Execute a [`CommandSpec`] under the given [`SandboxPolicy`].
    ///
    /// Enforces:
    /// - env allowlist: when `policy.env_allowlist` is non-empty, every key
    ///   in `spec.env` must be in the allowlist, otherwise
    ///   [`ChronoVmError::InvalidEnvKey`] is returned.
    /// - POSIX env keys: any key failing `[A-Za-z_][A-Za-z0-9_]*` is
    ///   rejected with [`ChronoVmError::InvalidEnvKey`].
    /// - shell quoting: `program` and every `args` entry are single-quoted;
    ///   `cwd` is single-quoted and prepended as `cd <cwd> && ...`.
    ///
    /// Lazily provisions a sandbox via [`ensure_sandbox`] if none is active.
    ///
    /// # Errors
    ///
    /// Propagates provisioning, HTTP/decode errors, and env validation errors.
    pub async fn execute(
        &self,
        spec: &CommandSpec,
        policy: &SandboxPolicy,
    ) -> Result<SandboxExecResult, ChronoVmError> {
        // Validate env keys against the POSIX rule.
        for key in spec.env.keys() {
            if !valid_env_key(key) {
                return Err(ChronoVmError::InvalidEnvKey(key.clone()));
            }
        }
        // Apply the allowlist filter: empty allowlist means "no env at all".
        let filtered_env: BTreeMap<String, String> = if policy.env_allowlist.is_empty() {
            BTreeMap::new()
        } else {
            spec.env
                .iter()
                .filter(|(k, _)| policy.env_allowlist.contains(k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        if !policy.allows_env(&spec.env.keys().cloned().collect::<Vec<_>>()) {
            // Anything outside the allowlist was present.
            return Err(ChronoVmError::InvalidPolicy(format!(
                "env key not in allowlist (allowed: {:?})",
                policy.env_allowlist
            )));
        }

        let sandbox_id = self.ensure_sandbox().await?;

        // Build the command line: program + args, each shell-quoted.
        let mut parts: Vec<String> = Vec::with_capacity(spec.args.len() + 1);
        parts.push(shell_quote(&spec.program.to_string_lossy()));
        for arg in &spec.args {
            parts.push(shell_quote(arg));
        }
        let mut cmd = parts.join(" ");

        // Apply timeout_ms as `timeout <secs> <program> ...` (POSIX seconds,
        // before `cd` so `timeout` never tries to exec the shell builtin `cd`).
        if let Some(ms) = spec.timeout_ms {
            let secs = ms.div_ceil(1000).max(1);
            cmd = format!("timeout {secs} {cmd}");
        }

        // Prepend `cd <cwd> && ...` when a cwd is set.
        if let Some(cwd) = spec.cwd.as_ref() {
            cmd = format!("cd {} && {}", shell_quote(&cwd.to_string_lossy()), cmd);
        }

        self.exec_on(&sandbox_id, &cmd, &filtered_env).await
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
        let out = self.exec_on(sandbox_id, &script, &BTreeMap::new()).await?;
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
        let out = self.exec_on(sandbox_id, &script, &BTreeMap::new()).await?;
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
    pub async fn fork(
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

// Re-export so callers can use the default constants without reaching into
// `client` directly.
#[allow(unused_imports)]
use crate::client::{DEFAULT_MEM_MIB as _DEFAULT_MEM_MIB, DEFAULT_TEMPLATE as _DEFAULT_TEMPLATE, DEFAULT_VCPUS as _DEFAULT_VCPUS};

/// Convenience: build a [`CommandSpec`] for a simple shell command.
///
/// ```
/// use openinterpreter_chronovm_sandbox::CommandSpec;
/// let spec = CommandSpec::new("echo").with_args(vec!["hello".to_string()]);
/// assert_eq!(spec.program.to_string_lossy(), "echo");
/// ```
impl CommandSpec {
    /// Builder: set `args`.
    #[must_use]
    pub fn with_args(mut self, args: Vec<String>) -> Self {
        self.args = args;
        self
    }

    /// Builder: set `cwd`.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<std::path::PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Builder: set `env`.
    #[must_use]
    pub fn with_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// Builder: set `timeout_ms`.
    #[must_use]
    pub fn with_timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }
}

/// Convenience: render the full command line that would be sent to the VM
/// for a [`CommandSpec`], without quoting or env filtering. Exposed for
/// tests and diagnostics.
#[must_use]
pub fn render_command_line_for_spec(spec: &CommandSpec) -> String {
    let mut parts = Vec::with_capacity(spec.args.len() + 1);
    parts.push(shell_quote(&spec.program.to_string_lossy()));
    for arg in &spec.args {
        parts.push(shell_quote(arg));
    }
    let mut cmd = parts.join(" ");
    if let Some(ms) = spec.timeout_ms {
        let secs = ms.div_ceil(1000).max(1);
        cmd = format!("timeout {secs} {cmd}");
    }
    if let Some(cwd) = spec.cwd.as_ref() {
        cmd = format!("cd {} && {}", shell_quote(&cwd.to_string_lossy()), cmd);
    }
    cmd
}

/// Whether a policy allows the given network access mode.
#[must_use]
pub fn policy_allows_network(policy: &SandboxPolicy) -> bool {
    matches!(
        policy.network_access,
        NetworkAccess::Full | NetworkAccess::Localhost
    )
}