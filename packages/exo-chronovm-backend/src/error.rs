//! Errors surfaced by the exo ChronoVM managed-agent backend.

use thiserror::Error;

use crate::client::API_KEY_ENV;
use crate::contract::BackendErrorKind;

/// The error taxonomy of the exo `AgentBackend` contract.
///
/// Mirrors the upstream exo `Error` variants, plus the setup-time variants
/// this crate needs to distinguish a misconfigured client from a remote
/// failure. [`BackendError::kind`] classifies each variant into the stable
/// [`BackendErrorKind`] taxonomy so callers can branch without parsing
/// message strings.
#[derive(Debug, Error)]
pub enum BackendError {
    /// The caller supplied an invalid definition, spec, or handle.
    #[error("invalid: {0}")]
    Invalid(String),
    /// The request was denied by policy or permissions.
    #[error("denied: {0}")]
    Denied(String),
    /// A required dependency or resource was unavailable.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// The backend does not support the requested operation.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A file / command operation failed inside the microVM.
    #[error("process failed: {0}")]
    Process(String),
    /// The agent's microVM terminated before the operation completed.
    #[error("terminated: {0}")]
    Terminated(String),
    /// The ChronoVM API key is missing or empty (setup-time failure).
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; free key: https://chronovm.com/studio?tab=billing)")]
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
    /// Classify this error into the stable [`BackendErrorKind`] taxonomy.
    #[must_use]
    pub fn kind(&self) -> BackendErrorKind {
        match self {
            Self::Invalid(_) | Self::MissingApiKey | Self::HttpSetup(_) => BackendErrorKind::Invalid,
            Self::Denied(_) => BackendErrorKind::Denied,
            Self::Unavailable(_) => BackendErrorKind::Unavailable,
            Self::Unsupported(_) => BackendErrorKind::Unsupported,
            Self::Terminated(_) => BackendErrorKind::Terminated,
            Self::Process(_) | Self::Remote { .. } | Self::Decode { .. } => BackendErrorKind::Failed,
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

impl From<serde_json::Error> for BackendError {
    fn from(e: serde_json::Error) -> Self {
        Self::Decode {
            operation: "json",
            message: e.to_string(),
        }
    }
}