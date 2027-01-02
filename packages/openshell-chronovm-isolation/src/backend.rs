//! The [`ChronoVmIsolationBackend`]: ChronoVM Edge REST implementation of the
//! OpenShell [`IsolationBackend`] contract, plus the ChronoVM superpowers
//! (`checkpoint_boundary`, `fork_boundary`, `sleep_boundary`,
//! `wake_boundary`).

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;
use tracing::{debug, info};

use crate::client::{
    build_command_with_timeout, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    ExecRequestPayload, ExecResponse, DEFAULT_GID, DEFAULT_UID, EXIT_SENTINEL_PREFIX,
    CMD_DONE_PREFIX,
};
use crate::contract::{
    BackendDescriptor, ChronoVmDescriptorPayload, ExecOutcome, ExecSpec, IsolationBackend,
    ResolvedWorkloadIdentity, CHRONOVM_BACKEND_NAME,
};
use crate::error::BackendError;

/// Classify an HTTP error status into the upstream [`BackendError`] taxonomy
/// so orchestrators can branch on [`BackendError::kind`] without parsing
/// message strings.
///
/// - `401` / `403` → [`BackendError::Denied`]
/// - `404` → [`BackendError::Unavailable`] (resource gone / not found)
/// - `428`/`429`/`503` → [`BackendError::Unavailable`] (capacity / rate limit)
/// - anything else non-success → [`BackendError::Remote`] (generic failure)
#[must_use]
pub fn map_status_error(status: reqwest::StatusCode, body: &str, operation: &'static str) -> BackendError {
    match status.as_u16() {
        401 | 403 => BackendError::Denied(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        404 => BackendError::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        429 | 503 => BackendError::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        _ => BackendError::Remote {
            operation,
            message: format!("HTTP {status}: {body}"),
        },
    }
}

/// Map a transport-level `reqwest` error, classifying connect failures as
/// [`BackendError::Unavailable`] and everything else as a generic remote
/// failure.
#[must_use]
pub fn map_transport_error(e: reqwest::Error, operation: &'static str) -> BackendError {
    if e.is_connect() {
        BackendError::Unavailable(format!("ChronoVM {operation} connect failed: {e}"))
    } else {
        BackendError::Remote {
            operation,
            message: e.to_string(),
        }
    }
}

/// Internal state tracked per attached identity.
#[derive(Debug, Clone)]
struct Attachment {
    sandbox_id: String,
}

impl Attachment {
    fn identity_key(identity: &ResolvedWorkloadIdentity) -> String {
        format!(
            "{}:{}:{}:{}:{}",
            identity.uid,
            identity.gid,
            identity.supplementary_gids.iter().map(u32::to_string).collect::<Vec<_>>().join(","),
            identity.source,
            identity.resource_digest,
        )
    }
}

/// ChronoVM-backed OpenShell isolation backend.
///
/// Each [`IsolationBackend::attach`] call provisions one ChronoVM Edge KVM
/// microVM (unless the exact same identity was already attached, in which
/// case the cached VM is reused). Attachments are tracked in an
/// `Arc<RwLock<HashMap<...>>>` keyed by the identity digest.
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); each method snapshots the state it needs,
/// drops the guard, then performs the remote call.
pub struct ChronoVmIsolationBackend {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    attachments: Arc<RwLock<HashMap<String, Attachment>>>,
}

impl ChronoVmIsolationBackend {
    /// Build a backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, BackendError> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "openshell-chronovm-isolation/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| BackendError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            attachments: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    /// Build a backend from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, BackendError> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build a backend with an explicit API key and default base URL.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, BackendError> {
        Self::new(ChronoVmConfig::new(crate::client::DEFAULT_BASE_URL, api_key))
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

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        api_key: &str,
        body: &impl serde::Serialize,
        operation: &'static str,
    ) -> Result<T, BackendError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "request"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        resp.json::<T>()
            .await
            .map_err(|e| BackendError::Decode {
                operation,
                message: e.to_string(),
            })
    }

    async fn send_empty_body(
        client: &reqwest::Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), BackendError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| map_transport_error(e, "request"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        Ok(())
    }

    /// Create a new sandbox from a template and return its public id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing sandbox id as
    /// [`BackendError::Decode`].
    async fn create_from_template(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, BackendError> {
        let req = CreateSandboxRequest {
            template: template.to_string(),
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "create sandbox",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(BackendError::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Run a raw shell command on `sandbox_id` and normalize the response.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the exec call.
    async fn exec_on(&self, sandbox_id: &str, command: &str) -> Result<ExecOutcome, BackendError> {
        let url = format!("{}/edge/v1/sandboxes/{}/exec", self.base(), sandbox_id);
        let wrapped = build_wrapped_command(command);
        let body = ExecRequestPayload { command: &wrapped };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;
        let stdout_raw = resp.raw_stdout();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);
        // Precedence: __OPENSHELL_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };
        Ok(ExecOutcome {
            exit_code,
            stdout: clean_stdout,
            stderr: resp.raw_stderr(),
        })
    }

    /// Snapshot the attachment for `identity_key`, cloning it out so no lock
    /// is held across the following `.await`s.
    async fn attachment(&self, identity_key: &str) -> Option<Attachment> {
        let state = self.attachments.read().await;
        state.get(identity_key).cloned()
    }

    /// Destroy a sandbox by id, treating `404` as idempotent success.
    async fn destroy_sandbox(&self, sandbox_id: &str) -> Result<(), BackendError> {
        let url = self.sandbox_url(sandbox_id);
        debug!("destroying sandbox {sandbox_id}");
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "destroy"))?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(map_status_error(status, &text, "destroy"))
        }
    }

    /// Take a Merkle CoW checkpoint of `sandbox_id` and return its id.
    ///
    /// Posts to the SINGULAR `/checkpoint` path with body `{}` and parses
    /// `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`BackendError::Decode`].
    async fn checkpoint_sandbox(&self, sandbox_id: &str) -> Result<String, BackendError> {
        let url = format!(
            "{}/edge/v1/sandboxes/{}/checkpoint",
            self.base(),
            sandbox_id
        );
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        extract_checkpoint_id(&resp).ok_or(BackendError::Decode {
            operation: "checkpoint",
            message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
        })
    }

    /// Hibernate `sandbox_id` at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn sleep_sandbox(&self, sandbox_id: &str) -> Result<(), BackendError> {
        let url = format!("{}/edge/v1/sandboxes/{}/sleep", self.base(), sandbox_id);
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the hibernated `sandbox_id`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn wake_sandbox(&self, sandbox_id: &str) -> Result<(), BackendError> {
        let url = format!("{}/edge/v1/sandboxes/{}/wake", self.base(), sandbox_id);
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }
}

#[async_trait]
impl IsolationBackend for ChronoVmIsolationBackend {
    fn backend_name(&self) -> &'static str {
        CHRONOVM_BACKEND_NAME
    }

    async fn attach(&self, descriptor: &BackendDescriptor) -> Result<ResolvedWorkloadIdentity, BackendError> {
        if descriptor.backend_name != CHRONOVM_BACKEND_NAME {
            return Err(BackendError::Descriptor(format!(
                "unsupported backend_name {:?}: expected {CHRONOVM_BACKEND_NAME:?}",
                descriptor.backend_name
            )));
        }
        let payload = descriptor.chronovm_payload()?;
        let template = payload
            .template
            .clone()
            .unwrap_or_else(|| self.cfg.template.clone());
        let vcpus = payload.vcpus.unwrap_or(self.cfg.vcpus);
        let mem_mib = payload.mem_mib.unwrap_or(self.cfg.mem_mib);

        let identity = ResolvedWorkloadIdentity::from_descriptor_payload(
            &payload,
            DEFAULT_UID,
            DEFAULT_GID,
        )?;
        let identity_key = Attachment::identity_key(&identity);

        // Re-attach fast path: an identical identity is already live, so no
        // new VM is provisioned.
        if let Some(existing) = self.attachment(&identity_key).await {
            info!("re-attaching existing sandbox {} for identity", existing.sandbox_id);
            return Ok(identity);
        }

        let sandbox_id = self.create_from_template(&template, vcpus, mem_mib).await?;
        info!("attached ChronoVM sandbox {sandbox_id} for identity");
        let raced_existing = {
            let state = self.attachments.read().await;
            state.get(&identity_key).map(|att| att.sandbox_id.clone())
        };
        match raced_existing {
            Some(existing) if existing != sandbox_id => {
                // A concurrent attach won the race; keep the registered VM
                // and destroy our duplicate to avoid leaks.
                debug!("discarding duplicate sandbox {sandbox_id}");
                let _ = self.destroy_sandbox(&sandbox_id).await;
            }
            _ => {
                let mut state = self.attachments.write().await;
                state
                    .entry(identity_key.clone())
                    .or_insert_with(|| Attachment {
                        sandbox_id: sandbox_id.clone(),
                    });
                // If a concurrent insert landed a different id, destroy ours.
                let registered = state.get(&identity_key).map(|a| a.sandbox_id.clone());
                drop(state);
                if let Some(reg) = registered {
                    if reg != sandbox_id {
                        let _ = self.destroy_sandbox(&sandbox_id).await;
                    }
                }
            }
        }
        Ok(identity)
    }

    async fn confirm_ready(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError> {
        let identity_key = Attachment::identity_key(identity);
        let attachment = self
            .attachment(&identity_key)
            .await
            .ok_or_else(|| BackendError::Confirm(format!("no attachment for identity (uid {})", identity.uid)))?;
        let probe = build_command_with_timeout("test -d /", None, Some(30));
        let command = format!("{}{}", identity.env_prefix(), probe);
        let out = self.exec_on(&attachment.sandbox_id, &command).await?;
        if out.exit_code == 0 {
            Ok(())
        } else {
            Err(BackendError::Confirm(format!(
                "readiness probe exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )))
        }
    }

    async fn exec(&self, identity: &ResolvedWorkloadIdentity, spec: &ExecSpec) -> Result<ExecOutcome, BackendError> {
        if spec.is_empty() {
            return Err(BackendError::Process("exec spec has empty argv".to_string()));
        }
        let identity_key = Attachment::identity_key(identity);
        let attachment = self
            .attachment(&identity_key)
            .await
            .ok_or_else(|| BackendError::Process(format!("no attachment for identity (uid {})", identity.uid)))?;
        let command = format!("{}{}", identity.env_prefix(), spec.render_command());
        let out = self.exec_on(&attachment.sandbox_id, &command).await?;
        if out.exit_code == 124 || out.exit_code == 137 {
            // `timeout(1)` conventions: 124 = timed out, 137 = SIGKILL'd.
            return Err(BackendError::Process(format!(
                "command timed out (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(out)
    }

    async fn write_file(&self, identity: &ResolvedWorkloadIdentity, path: &str, content: &str) -> Result<(), BackendError> {
        let identity_key = Attachment::identity_key(identity);
        let attachment = self
            .attachment(&identity_key)
            .await
            .ok_or_else(|| BackendError::Process(format!("no attachment for identity (uid {})", identity.uid)))?;
        let encoded = encode_base64(content.as_bytes());
        let script = build_write_file_script(path, &encoded);
        let out = self.exec_on(&attachment.sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(BackendError::Process(format!(
                "write_file {path} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(())
    }

    async fn read_file(&self, identity: &ResolvedWorkloadIdentity, path: &str) -> Result<String, BackendError> {
        let identity_key = Attachment::identity_key(identity);
        let attachment = self
            .attachment(&identity_key)
            .await
            .ok_or_else(|| BackendError::Process(format!("no attachment for identity (uid {})", identity.uid)))?;
        let script = build_read_file_script(path);
        let out = self.exec_on(&attachment.sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(BackendError::Process(format!(
                "read_file {path} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        let bytes = decode_base64_lenient(&out.stdout).ok_or(BackendError::Decode {
            operation: "read_file",
            message: "guest payload is not valid base64".to_string(),
        })?;
        String::from_utf8(bytes).map_err(|e| BackendError::Decode {
            operation: "read_file",
            message: format!("invalid UTF-8: {e}"),
        })
    }

    async fn terminate(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError> {
        let identity_key = Attachment::identity_key(identity);
        let attachment = {
            let mut state = self.attachments.write().await;
            state.remove(&identity_key)
        };
        match attachment {
            Some(att) => self.destroy_sandbox(&att.sandbox_id).await,
            None => Ok(()), // idempotent
        }
    }
}

impl ChronoVmIsolationBackend {
    /// ChronoVM superpower: take a Merkle CoW checkpoint of the sandbox
    /// backing `identity` and return the checkpoint id.
    ///
    /// # Errors
    ///
    /// Propagates [`BackendError::Process`] when the identity is not
    /// attached, or [`BackendError::Decode`] when the checkpoint id is
    /// missing from the response.
    pub async fn checkpoint_boundary(&self, identity: &ResolvedWorkloadIdentity) -> Result<String, BackendError> {
        let identity_key = Attachment::identity_key(identity);
        let attachment = self
            .attachment(&identity_key)
            .await
            .ok_or_else(|| {
                BackendError::Process(format!("no attachment for identity (uid {})", identity.uid))
            })?;
        self.checkpoint_sandbox(&attachment.sandbox_id).await
    }

    /// ChronoVM superpower: fork a NEW microVM from a checkpoint of the
    /// sandbox backing `identity` (Merkle CoW clone, ~11 ms). Returns the
    /// new sandbox's id.
    ///
    /// # Errors
    ///
    /// Propagates [`BackendError::Process`] when the identity is not
    /// attached, or HTTP/decode errors from the create call.
    pub async fn fork_boundary(&self, identity: &ResolvedWorkloadIdentity) -> Result<String, BackendError> {
        let ckpt_id = self.checkpoint_boundary(identity).await?;
        self.create_from_template(&ckpt_id, self.cfg.vcpus, self.cfg.mem_mib)
            .await
    }

    /// ChronoVM superpower: hibernate the sandbox backing `identity` at
    /// `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates [`BackendError::Process`] when the identity is not
    /// attached, or HTTP errors from the sleep call.
    pub async fn sleep_boundary(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError> {
        let identity_key = Attachment::identity_key(identity);
        let attachment = self
            .attachment(&identity_key)
            .await
            .ok_or_else(|| {
                BackendError::Process(format!("no attachment for identity (uid {})", identity.uid))
            })?;
        self.sleep_sandbox(&attachment.sandbox_id).await
    }

    /// ChronoVM superpower: wake the hibernated sandbox backing `identity`.
    ///
    /// # Errors
    ///
    /// Propagates [`BackendError::Process`] when the identity is not
    /// attached, or HTTP errors from the wake call.
    pub async fn wake_boundary(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError> {
        let identity_key = Attachment::identity_key(identity);
        let attachment = self
            .attachment(&identity_key)
            .await
            .ok_or_else(|| {
                BackendError::Process(format!("no attachment for identity (uid {})", identity.uid))
            })?;
        self.wake_sandbox(&attachment.sandbox_id).await
    }

    /// Destroy an arbitrary sandbox by id, even one never registered through
    /// [`IsolationBackend::attach`] (e.g. a VM produced by
    /// [`ChronoVmIsolationBackend::fork_boundary`]). `404` is treated as
    /// idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_sandbox_by_id(&self, sandbox_id: &str) -> Result<(), BackendError> {
        self.destroy_sandbox(sandbox_id).await
    }

    /// Render the descriptor payload used by [`ChronoVmDescriptorPayload`]
    /// for a full identity round-trip, exposed for tests and diagnostics.
    #[must_use]
    pub fn descriptor_for(identity: &ResolvedWorkloadIdentity) -> BackendDescriptor {
        ChronoVmDescriptorPayload::try_from(identity.clone())
            .map(|payload| payload.to_descriptor())
            .unwrap_or_else(|_| BackendDescriptor::new(CHRONOVM_BACKEND_NAME, b"{}".to_vec()))
    }
}

/// Re-export for callers building descriptors with default identity fields.
pub use crate::client::{DEFAULT_GID as _DEFAULT_GID, DEFAULT_UID as _DEFAULT_UID};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_name_is_stable() {
        assert_eq!(CHRONOVM_BACKEND_NAME, "chronovm");
    }

    #[test]
    fn isolation_backend_trait_is_object_safe_and_send_sync() {
        fn _assert<T: IsolationBackend>() {}
        _assert::<ChronoVmIsolationBackend>();
        fn _assert_obj(_: &dyn IsolationBackend) {}
    }
}