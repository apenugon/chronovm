//! Errors surfaced by the zeroshot ChronoVM cluster worker backend.

use thiserror::Error;

use crate::client::API_KEY_ENV;

/// The error taxonomy of the zeroshot `ClusterWorkerBackend` contract.
///
/// Mirrors the upstream zeroshot error variants, plus the setup-time variants
/// this crate needs to distinguish a misconfigured client from a remote
/// failure. [`Error::kind`] classifies each variant into the stable
/// [`ErrorKind`] taxonomy so callers can branch without parsing message
/// strings.
#[derive(Debug, Error)]
pub enum Error {
    /// The caller supplied an invalid spec, request, or handle.
    #[error("invalid: {0}")]
    Invalid(String),
    /// The request itself was malformed (blank worker_id, empty command, ...).
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// The request was denied by policy or permissions.
    #[error("denied: {0}")]
    Denied(String),
    /// A required dependency or resource was unavailable.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// A file / command operation failed inside the microVM.
    #[error("process failed: {0}")]
    Process(String),
    /// The worker's microVM terminated before the operation completed.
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
    /// The blocking wait exceeded its budget.
    #[error("timed out: {0}")]
    Timeout(String),
}

impl Error {
    /// Classify this error into a coarse [`ErrorKind`] suitable for retry
    /// decisions.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Invalid(_) | Self::MissingApiKey | Self::HttpSetup(_) | Self::InvalidRequest(_) => {
                ErrorKind::Invalid
            }
            Self::Denied(_) => ErrorKind::Denied,
            Self::Unavailable(_) => ErrorKind::Unavailable,
            Self::Terminated(_) => ErrorKind::Terminated,
            Self::Process(_) | Self::Remote { .. } | Self::Decode { .. } => ErrorKind::Failed,
            Self::Timeout(_) => ErrorKind::Timeout,
        }
    }

    /// Convert to the `String` error type (for interop with traits that use
    /// `Result<T, String>`).
    #[must_use]
    pub fn into_string(self) -> String {
        self.to_string()
    }
}

/// Coarse error classification for callers that want uniform retry /
/// backoff behaviour across the whole taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// Malformed request or setup-time configuration error.
    Invalid,
    /// Denied by policy or permissions.
    Denied,
    /// A resource was temporarily unavailable.
    Unavailable,
    /// The operation failed.
    Failed,
    /// The operation timed out.
    Timeout,
    /// The worker terminated.
    Terminated,
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid"),
            Self::Denied => f.write_str("denied"),
            Self::Unavailable => f.write_str("unavailable"),
            Self::Failed => f.write_str("failed"),
            Self::Timeout => f.write_str("timeout"),
            Self::Terminated => f.write_str("terminated"),
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Self::Remote {
            operation: "request",
            message: e.to_string(),
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Decode {
            operation: "json",
            message: e.to_string(),
        }
    }
}

use std::fmt;