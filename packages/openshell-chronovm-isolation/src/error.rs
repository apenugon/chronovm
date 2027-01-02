//! Errors surfaced by the OpenShell ChronoVM isolation backend.
use thiserror::Error;

use crate::client::API_KEY_ENV;
use crate::contract::BackendErrorKind;

/// The error taxonomy of the OpenShell `IsolationBackend` contract.
///
/// Mirrors the upstream `BackendError` variants exactly. [`BackendError::kind`]
/// classifies each variant into the upstream [`BackendErrorKind`] taxonomy.
#[derive(Debug, Error)]
pub enum BackendError {
    /// The caller supplied an invalid descriptor (bad payload, unknown
    /// backend, malformed JSON).
    #[error("descriptor error: {0}")]
    Descriptor(String),
    /// The request was denied by policy or permissions.
    #[error("denied: {0}")]
    Denied(String),
    /// A required dependency or resource was unavailable.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// The backend does not support the requested operation.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// Attaching the descriptor failed.
    #[error("attach failed: {0}")]
    Attach(String),
    /// The workload never became ready.
    #[error("confirm_ready failed: {0}")]
    Confirm(String),
    /// An exec / file-I/O operation failed inside the workload.
    #[error("process failed: {0}")]
    Process(String),
    /// The workload terminated before the operation completed.
    #[error("terminated: {0}")]
    Terminated(String),
    /// The ChronoVM API key is missing or empty (setup-time failure).
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; get a free key at https://chronovm.com/studio?tab=billing)")]
    MissingApiKey,
    /// The HTTP client could not be constructed (setup-time failure).
    #[error("http client: {0}")]
    HttpSetup(String),
    /// A remote ChronoVM Edge request failed (transport or HTTP status).
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, e.g. `create sandbox`.
        operation: &'static str,
        /// Transport or provider-level message.
        message: String,
    },
    /// A response payload was missing an expected field.
    #[error("ChronoVM {operation} response: {message}")]
    Decode {
        /// The operation that produced the bad payload.
        operation: &'static str,
        /// What went wrong decoding it.
        message: String,
    },
}

impl BackendError {
    /// Classify this error into the upstream [`BackendErrorKind`] taxonomy.
    #[must_use]
    pub fn kind(&self) -> BackendErrorKind {
        match self {
            Self::Descriptor(_) | Self::MissingApiKey | Self::HttpSetup(_) => BackendErrorKind::Invalid,
            Self::Denied(_) => BackendErrorKind::Denied,
            Self::Unavailable(_) => BackendErrorKind::Unavailable,
            Self::Unsupported(_) => BackendErrorKind::Unsupported,
            Self::Terminated(_) => BackendErrorKind::Terminated,
            Self::Attach(_) | Self::Confirm(_) | Self::Process(_) | Self::Remote { .. } => {
                BackendErrorKind::Failed
            }
            Self::Decode { .. } => BackendErrorKind::Failed,
        }
    }

    /// Convert to the `String` error type (for interop with traits that use
    /// `Result<T, String>`).
    #[must_use]
    pub fn into_string(self) -> String {
        self.to_string()
    }
}

impl From<reqwest::Error> for BackendError {
    fn from(e: reqwest::Error) -> Self {
        Self::Remote {
            operation: "request",
            message: e.to_string(),
        }
    }
}

/// Errors surfaced while resolving a [`crate::contract::BackendDescriptor`]
/// into a [`crate::contract::ResolvedWorkloadIdentity`].
///
/// Mirrors the upstream `ResolveError` variants exactly.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ResolveError {
    /// The descriptor was not found / not resolvable by this backend.
    #[error("descriptor not found")]
    NotFound,
    /// Resolution failed for a backend-specific reason.
    #[error("resolve failed: {0}")]
    Failed(String),
}