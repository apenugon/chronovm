//! The upstream OpenShell isolation contract, re-declared inline to avoid
//! pulling in the whole `ai-openshell/openshell` workspace.
//!
//! Mirrors `crates/openshell-isolation-interface/src/contract.rs`:
//! [`IsolationBackend`], [`BackendDescriptor`], [`ResolvedWorkloadIdentity`],
//! [`ExecSpec`], [`ExecOutcome`], [`BackendErrorKind`], plus the
//! [`ChronoVmDescriptorPayload`] JSON codec that this crate uses to map
//! OpenShell descriptors onto ChronoVM microVM parameters.

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::{BackendError, ResolveError};

/// The stable name reported by [`ChronoVmIsolationBackend`].
pub const CHRONOVM_BACKEND_NAME: &str = "chronovm";

/// The `backend_name` accepted inside a [`BackendDescriptor`] payload when
/// targeting ChronoVM.
pub const CHRONOVM_PAYLOAD_BACKEND: &str = "chronovm";

/// Stable identifier for the class of failure a [`BackendError`] represents.
///
/// Mirrors the upstream `BackendErrorKind` taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendErrorKind {
    /// The caller supplied an invalid descriptor / spec / identity.
    Invalid,
    /// The request was denied by policy or permissions.
    Denied,
    /// A required dependency or resource was unavailable.
    Unavailable,
    /// The backend does not support the requested operation.
    Unsupported,
    /// A generic failure occurred.
    Failed,
    /// The workload terminated before the operation completed.
    Terminated,
}

impl fmt::Display for BackendErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid"),
            Self::Denied => f.write_str("denied"),
            Self::Unavailable => f.write_str("unavailable"),
            Self::Unsupported => f.write_str("unsupported"),
            Self::Failed => f.write_str("failed"),
            Self::Terminated => f.write_str("terminated"),
        }
    }
}

/// Opaque descriptor handle handed to [`IsolationBackend::attach`].
///
/// Mirrors the upstream `BackendDescriptor` exactly. `payload` is
/// backend-specific; for ChronoVM it is the JSON encoding of a
/// [`ChronoVmDescriptorPayload`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendDescriptor {
    /// Stable backend identifier, e.g. `chronovm`.
    pub backend_name: String,
    /// Backend-specific serialized payload.
    pub payload: Vec<u8>,
}

impl BackendDescriptor {
    /// Build a descriptor with an explicitly encoded payload.
    #[must_use]
    pub fn new(backend_name: impl Into<String>, payload: impl Into<Vec<u8>>) -> Self {
        Self {
            backend_name: backend_name.into(),
            payload: payload.into(),
        }
    }

    /// Decode the payload as the ChronoVM JSON descriptor codec.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Descriptor`] when the payload is not valid
    /// UTF-8 JSON matching [`ChronoVmDescriptorPayload`].
    #[must_use = "a decoded payload should be used or inspected"]
    pub fn chronovm_payload(&self) -> Result<ChronoVmDescriptorPayload, BackendError> {
        ChronoVmDescriptorPayload::from_payload_bytes(&self.payload)
    }
}

/// ChronoVM-specific JSON payload embedded in a [`BackendDescriptor`].
///
/// This is the codec this crate uses to map an OpenShell isolation
/// descriptor onto ChronoVM microVM parameters. Every field is optional so
/// the runtime can override defaults; missing values fall back to
/// [`crate::client`] defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChronoVmDescriptorPayload {
    /// Sandbox template id (defaults to [`crate::client::DEFAULT_TEMPLATE`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// vCPU count for the microVM (defaults to [`crate::client::DEFAULT_VCPUS`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcpus: Option<u32>,
    /// Memory (MiB) for the microVM (defaults to [`crate::client::DEFAULT_MEM_MIB`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_mib: Option<u32>,
    /// Unix UID to run the workload as inside the microVM. Must be `> 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<u32>,
    /// Unix GID to run the workload as inside the microVM. Must be `> 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gid: Option<u32>,
    /// Supplementary Unix GIDs. None may be `0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplementary_gids: Option<Vec<u32>>,
    /// Provenance label recorded on the resolved identity (must be non-empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Content digest of the workload resource (must be non-empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_digest: Option<String>,
}

impl ChronoVmDescriptorPayload {
    /// Decode a JSON payload from raw descriptor bytes.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Descriptor`] when the bytes are not valid
    /// UTF-8 JSON.
    #[must_use = "a decoded payload should be used or inspected"]
    pub fn from_payload_bytes(payload: &[u8]) -> Result<Self, BackendError> {
        let text = std::str::from_utf8(payload)
            .map_err(|e| BackendError::Descriptor(format!("payload is not valid UTF-8: {e}")))?;
        serde_json::from_str(text)
            .map_err(|e| BackendError::Descriptor(format!("payload is not valid JSON: {e}")))
    }

    /// Encode this payload as JSON bytes for embedding in a
    /// [`BackendDescriptor`].
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Descriptor`] when the payload cannot be
    /// serialized (should not happen for this plain-data struct).
    #[must_use = "encoded bytes should be used or inspected"]
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, BackendError> {
        serde_json::to_vec(self)
            .map_err(|e| BackendError::Descriptor(format!("payload serialization: {e}")))
    }

    /// Build a [`BackendDescriptor`] targeting ChronoVM with this payload.
    #[must_use]
    pub fn to_descriptor(&self) -> BackendDescriptor {
        // Fall back to `{}` if serialization somehow fails; the payload is a
        // plain struct so this never happens in practice, and `attach` will
        // surface a clean `Descriptor` error at decode time if it ever does.
        let payload = self.to_payload_bytes().unwrap_or_else(|_| b"{}".to_vec());
        BackendDescriptor::new(CHRONOVM_BACKEND_NAME, payload)
    }
}

/// Validated, runtime-resolved workload identity.
///
/// Mirrors the upstream `ResolvedWorkloadIdentity` exactly, including strict
/// validation rules: `uid != 0`, `gid != 0`, no zero in
/// `supplementary_gids`, non-empty `source` and `resource_digest`.
/// `supplementary_gids` are deduplicated and sorted on construction.
///
/// Serde deserialization routes through [`TryFrom`] so invalid zero-UID
/// descriptors NEVER bypass validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedWorkloadIdentity {
    /// Unix UID (must be `> 0`).
    pub uid: u32,
    /// Unix GID (must be `> 0`).
    pub gid: u32,
    /// Supplementary Unix GIDs (deduplicated, sorted, none may be `0`).
    pub supplementary_gids: Vec<u32>,
    /// Provenance label (must be non-empty).
    pub source: String,
    /// Content digest of the workload resource (must be non-empty).
    pub resource_digest: String,
}

impl ResolvedWorkloadIdentity {
    /// Build and validate a new identity.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Invalid`] when:
    /// - `uid == 0`
    /// - `gid == 0`
    /// - `supplementary_gids.contains(&0)`
    /// - `source` is empty (after trimming)
    /// - `resource_digest` is empty (after trimming)
    #[must_use = "a validated identity should be used or inspected"]
    pub fn new(
        uid: u32,
        gid: u32,
        supplementary_gids: Vec<u32>,
        source: impl Into<String>,
        resource_digest: impl Into<String>,
    ) -> Result<Self, BackendError> {
        if uid == 0 {
            return Err(BackendError::Descriptor("uid must be > 0 (root rejected)".to_string()));
        }
        if gid == 0 {
            return Err(BackendError::Descriptor("gid must be > 0 (root group rejected)".to_string()));
        }
        if supplementary_gids.contains(&0) {
            return Err(BackendError::Descriptor(
                "supplementary_gids must not contain 0 (root group rejected)".to_string(),
            ));
        }
        let source = source.into();
        if source.trim().is_empty() {
            return Err(BackendError::Descriptor("source must not be empty".to_string()));
        }
        let resource_digest = resource_digest.into();
        if resource_digest.trim().is_empty() {
            return Err(BackendError::Descriptor("resource_digest must not be empty".to_string()));
        }
        let mut supplementary_gids = supplementary_gids;
        supplementary_gids.sort_unstable();
        supplementary_gids.dedup();
        Ok(Self {
            uid,
            gid,
            supplementary_gids,
            source,
            resource_digest,
        })
    }

    /// Resolve an identity from a decoded [`ChronoVmDescriptorPayload`],
    /// applying the configured defaults for any missing field.
    ///
    /// # Errors
    ///
    /// Propagates [`ResolvedWorkloadIdentity::new`] validation errors and
    /// [`BackendError::Descriptor`] when required fields (`source`,
    /// `resource_digest`) are absent from the payload.
    #[must_use = "a validated identity should be used or inspected"]
    pub fn from_descriptor_payload(
        payload: &ChronoVmDescriptorPayload,
        default_uid: u32,
        default_gid: u32,
    ) -> Result<Self, BackendError> {
        let uid = payload.uid.unwrap_or(default_uid);
        let gid = payload.gid.unwrap_or(default_gid);
        let supplementary_gids = payload.supplementary_gids.clone().unwrap_or_default();
        let source = payload.source.clone().ok_or_else(|| {
            BackendError::Descriptor("payload missing required field: source".to_string())
        })?;
        let resource_digest = payload.resource_digest.clone().ok_or_else(|| {
            BackendError::Descriptor("payload missing required field: resource_digest".to_string())
        })?;
        Self::new(uid, gid, supplementary_gids, source, resource_digest)
    }

    /// Render the `sudo -u`/`chroot`-style identity preamble exported before
    /// every exec call, e.g. `export __OPENSHELL_UID='1000' ... `.
    #[must_use]
    pub fn env_prefix(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "export __OPENSHELL_UID={} __OPENSHELL_GID={} __OPENSHELL_SUPPLEMENTARY_GIDS={} && ",
            crate::client::shell_quote(&self.uid.to_string()),
            crate::client::shell_quote(&self.gid.to_string()),
            crate::client::shell_quote(
                &self
                    .supplementary_gids
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        ));
        out
    }
}

impl TryFrom<ResolvedWorkloadIdentity> for ChronoVmDescriptorPayload {
    type Error = BackendError;

    fn try_from(value: ResolvedWorkloadIdentity) -> Result<Self, Self::Error> {
        Ok(Self {
            template: None,
            vcpus: None,
            mem_mib: None,
            uid: Some(value.uid),
            gid: Some(value.gid),
            supplementary_gids: Some(value.supplementary_gids),
            source: Some(value.source),
            resource_digest: Some(value.resource_digest),
        })
    }
}

impl<'de> Deserialize<'de> for ResolvedWorkloadIdentity {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            uid: u32,
            gid: u32,
            #[serde(default)]
            supplementary_gids: Vec<u32>,
            source: String,
            resource_digest: String,
        }
        let raw = Raw::deserialize(deserializer)?;
        Self::new(
            raw.uid,
            raw.gid,
            raw.supplementary_gids,
            raw.source,
            raw.resource_digest,
        )
        .map_err(serde::de::Error::custom)
    }
}

/// Command specification passed to [`IsolationBackend::exec`].
///
/// Mirrors the upstream `ExecSpec` exactly.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecSpec {
    /// argv[0..n] to execute.
    pub argv: Vec<String>,
    /// Working directory inside the sandbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Environment variables, exported in deterministic (sorted) order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Wall-clock timeout in seconds applied via `timeout <secs>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

impl ExecSpec {
    /// Build a spec from a bare argv with no cwd/env/timeout.
    #[must_use]
    pub fn from_argv(argv: Vec<String>) -> Self {
        Self {
            argv,
            cwd: None,
            env: BTreeMap::new(),
            timeout_secs: None,
        }
    }

    /// Render the shell command line for this spec: sorted `export`s, then
    /// `timeout <secs>` BEFORE `cd <cwd> && ...`, then the argv quoted for
    /// POSIX `sh`.
    #[must_use]
    pub fn render_command(&self) -> String {
        let mut cmd = String::new();
        for (k, v) in &self.env {
            cmd.push_str(&format!(
                "export {}={} && ",
                crate::client::shell_quote(k),
                crate::client::shell_quote(v)
            ));
        }
        if let Some(secs) = self.timeout_secs {
            if secs > 0 {
                cmd.push_str(&format!("timeout {secs} "));
            }
        }
        let mut quoted_argv: Vec<String> = Vec::with_capacity(self.argv.len());
        for arg in &self.argv {
            quoted_argv.push(crate::client::shell_quote(arg));
        }
        let joined = quoted_argv.join(" ");
        if let Some(cwd) = &self.cwd {
            cmd.push_str(&format!(
                "cd {} && {joined}",
                crate::client::shell_quote(cwd)
            ));
        } else {
            cmd.push_str(&joined);
        }
        cmd
    }

    /// Whether this spec would run anything at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.argv.is_empty()
    }
}

/// Outcome of a successful [`IsolationBackend::exec`] call.
///
/// Mirrors the upstream `ExecOutcome` exactly.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecOutcome {
    /// Process exit code (0 for success).
    pub exit_code: i32,
    /// Captured stdout after sentinel stripping.
    pub stdout: String,
    /// Captured stderr.
    pub stderr: String,
}

/// The OpenShell isolation backend contract, re-declared inline to avoid
/// pulling in the whole `ai-openshell/openshell` workspace.
///
/// Object-safe (`dyn IsolationBackend`) and `Send + Sync` so a single backend
/// can be shared across async tasks.
#[async_trait]
pub trait IsolationBackend: Send + Sync {
    /// Stable backend identifier, e.g. `chronovm`.
    fn backend_name(&self) -> &'static str;

    /// Attach a previously-minted descriptor, provisioning (or re-attaching
    /// to) the backing microVM and validating the workload identity.
    async fn attach(&self, descriptor: &BackendDescriptor) -> Result<ResolvedWorkloadIdentity, BackendError>;

    /// Probe the attached workload until it is ready to accept `exec` calls.
    async fn confirm_ready(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError>;

    /// Execute `spec` inside the attached workload.
    async fn exec(&self, identity: &ResolvedWorkloadIdentity, spec: &ExecSpec) -> Result<ExecOutcome, BackendError>;

    /// Write `content` to `path` inside the attached workload.
    async fn write_file(&self, identity: &ResolvedWorkloadIdentity, path: &str, content: &str) -> Result<(), BackendError>;

    /// Read `path` from the attached workload as a UTF-8 string.
    async fn read_file(&self, identity: &ResolvedWorkloadIdentity, path: &str) -> Result<String, BackendError>;

    /// Tear the attached workload down (idempotent).
    async fn terminate(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError>;

    /// Resolve a descriptor's payload into a [`ResolvedWorkloadIdentity`]
    /// without attaching. Provided by default in terms of
    /// [`ChronoVmDescriptorPayload`] decoding; override for custom codecs.
    ///
    /// # Errors
    ///
    /// Propagates decode and validation errors.
    async fn resolve(&self, descriptor: &BackendDescriptor) -> Result<ResolvedWorkloadIdentity, ResolveError> {
        let payload = descriptor
            .chronovm_payload()
            .map_err(|e| ResolveError::Failed(e.to_string()))?;
        ResolvedWorkloadIdentity::from_descriptor_payload(&payload, 1000, 1000)
            .map_err(|e| match e.kind() {
                BackendErrorKind::Invalid => ResolveError::Failed(e.to_string()),
                _ => ResolveError::Failed(e.to_string()),
            })
    }
}