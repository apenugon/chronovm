//! Error taxonomy for Moli Browser ChronoVM profile operations.

use std::fmt;

use thiserror::Error;

use crate::client::API_KEY_ENV;

/// Error types for profile lifecycle, CDP automation, and ChronoVM transport.
#[derive(Debug, Error)]
pub enum Error {
    /// Invalid profile spec, request, or configuration.
    #[error("invalid: {0}")]
    Invalid(String),

    /// Unsupported render mode or operation.
    #[error("unsupported: {0}")]
    Unsupported(String),

    /// CDP automation script failed inside the microVM.
    #[error("cdp failed: {0}")]
    Cdp(String),

    /// Profile lifecycle state transition rejected.
    #[error("profile state: {0}")]
    ProfileState(String),

    /// I/O error.
    #[error("io: {0}")]
    Io(String),

    /// Cookie sync or read error.
    #[error("cookie: {0}")]
    Cookie(String),

    /// Cleanup could not be confirmed.
    #[error("cleanup: {0}")]
    CleanupUnconfirmed(String),

    /// ChronoVM API key missing or empty.
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key; trial: curl -X POST https://chronovm.com/edge/v1/agent/trial)")]
    MissingApiKey,

    /// HTTP client construction failed.
    #[error("http client: {0}")]
    HttpSetup(String),

    /// ChronoVM Edge request failed.
    #[error("ChronoVM {operation} failed: {message}")]
    Http {
        /// Operation that failed.
        operation: &'static str,
        /// Transport or provider error.
        message: String,
    },

    /// Response decode or shape error.
    #[error("ChronoVM {operation} response: {message}")]
    Decode {
        /// Operation that produced bad payload.
        operation: &'static str,
        /// Decode message.
        message: String,
    },

    /// Operation exceeded budget.
    #[error("timed out: {0}")]
    Timeout(String),

    /// Resource unavailable.
    #[error("unavailable: {0}")]
    Unavailable(String),

    /// Denied by permissions.
    #[error("denied: {0}")]
    Denied(String),
}

impl Error {
    /// Classify error into coarse [`ErrorKind`].
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Invalid(_) | Self::MissingApiKey | Self::HttpSetup(_) => ErrorKind::Invalid,
            Self::Unsupported(_) => ErrorKind::Unsupported,
            Self::Denied(_) => ErrorKind::Denied,
            Self::Unavailable(_) => ErrorKind::Unavailable,
            Self::Cdp(_)
            | Self::ProfileState(_)
            | Self::Cookie(_)
            | Self::Http { .. }
            | Self::Decode { .. } => ErrorKind::Failed,
            Self::Timeout(_) => ErrorKind::Timeout,
            Self::Io(_) => ErrorKind::Io,
            Self::CleanupUnconfirmed(_) => ErrorKind::CleanupUnconfirmed,
        }
    }
}

/// Coarse error classification for retry/backoff logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Malformed request or setup config.
    Invalid,
    /// Unsupported operation.
    Unsupported,
    /// Denied by policy.
    Denied,
    /// Temporarily unavailable.
    Unavailable,
    /// Failed.
    Failed,
    /// Timed out.
    Timeout,
    /// I/O error.
    Io,
    /// Cleanup unconfirmed.
    CleanupUnconfirmed,
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid"),
            Self::Unsupported => f.write_str("unsupported"),
            Self::Denied => f.write_str("denied"),
            Self::Unavailable => f.write_str("unavailable"),
            Self::Failed => f.write_str("failed"),
            Self::Timeout => f.write_str("timeout"),
            Self::Io => f.write_str("io"),
            Self::CleanupUnconfirmed => f.write_str("cleanup_unconfirmed"),
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Self::Http {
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