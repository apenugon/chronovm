//! Error taxonomy for RTK token-saving ChronoVM proxy operations.

use std::fmt;

use thiserror::Error;

use crate::client::API_KEY_ENV;

/// Error types for RTK proxy session lifecycle, compaction, and ChronoVM transport.
#[derive(Debug, Error)]
pub enum Error {
    /// Invalid proxy spec, command, or configuration.
    #[error("invalid: {0}")]
    Invalid(String),

    /// Compaction profile or output transformation failed.
    #[error("compaction: {0}")]
    Compaction(String),

    /// Process or command failed inside the microVM.
    #[error("process failed: {0}")]
    Process(String),

    /// Session lifecycle state transition rejected.
    #[error("state transition rejected: {0}")]
    State(String),

    /// I/O error during file or network operation.
    #[error("io: {0}")]
    Io(String),

    /// Cleanup could not be confirmed.
    #[error("cleanup unconfirmed: {0}")]
    CleanupUnconfirmed(String),

    /// ChronoVM API key is missing or empty.
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; free trial: curl -X POST https://chronovm.com/edge/v1/agent/trial)")]
    MissingApiKey,

    /// HTTP client could not be constructed.
    #[error("http client: {0}")]
    HttpSetup(String),

    /// Remote ChronoVM Edge request failed.
    #[error("ChronoVM {operation} failed: {message}")]
    Http {
        /// Operation that failed.
        operation: &'static str,
        /// Transport or provider-level message.
        message: String,
    },

    /// Response payload decode/shape error.
    #[error("ChronoVM {operation} response: {message}")]
    Decode {
        /// Operation that produced the bad payload.
        operation: &'static str,
        /// Decode message.
        message: String,
    },

    /// Operation exceeded its wall-clock budget.
    #[error("timed out: {0}")]
    Timeout(String),

    /// Resource temporarily unavailable.
    #[error("unavailable: {0}")]
    Unavailable(String),

    /// Request denied by permissions.
    #[error("denied: {0}")]
    Denied(String),
}

impl Error {
    /// Classify this error into a coarse [`ErrorKind`].
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Invalid(_) | Self::MissingApiKey | Self::HttpSetup(_) => ErrorKind::Invalid,
            Self::Compaction(_) => ErrorKind::Compaction,
            Self::Denied(_) => ErrorKind::Denied,
            Self::Unavailable(_) => ErrorKind::Unavailable,
            Self::Process(_) | Self::State(_) | Self::Http { .. } | Self::Decode { .. } => {
                ErrorKind::Failed
            }
            Self::Timeout(_) => ErrorKind::Timeout,
            Self::Io(_) => ErrorKind::Io,
            Self::CleanupUnconfirmed(_) => ErrorKind::CleanupUnconfirmed,
        }
    }
}

/// Coarse classification for retry/backoff decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Malformed request or setup-time config.
    Invalid,
    /// Compaction or output transformation failed.
    Compaction,
    /// Denied by policy or permissions.
    Denied,
    /// Temporarily unavailable.
    Unavailable,
    /// Failed.
    Failed,
    /// Timed out.
    Timeout,
    /// I/O failure.
    Io,
    /// Cleanup unconfirmed.
    CleanupUnconfirmed,
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid"),
            Self::Compaction => f.write_str("compaction"),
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