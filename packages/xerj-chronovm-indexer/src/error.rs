//! Errors surfaced by the XERJ ChronoVM indexer crate.
//!
//! The taxonomy covers XERJ's indexing lifecycle semantics (corpus spec
//! validation, memory path denials, snapshot/fork receipts) plus ChronoVM
//! transport/HTTP/decode/process variants.

use std::fmt;

use thiserror::Error;

use crate::client::API_KEY_ENV;

/// The error taxonomy of the XERJ ChronoVM indexer crate.
#[derive(Debug, Error)]
pub enum Error {
    /// The caller supplied an invalid argument, request, or configuration
    /// (e.g. an empty corpus name, a relative workspace dir, or a memory key
    /// that would escape `/workspace/__memory/<namespace>/`).
    #[error("invalid: {0}")]
    Invalid(String),
    /// The operation is unsupported by ChronoVM.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A file / command operation failed inside the microVM (e.g. a failed
    /// index build, a missing document, or a non-zero writer exit).
    #[error("process failed: {0}")]
    Process(String),
    /// The corpus lifecycle state rejected the requested operation.
    #[error("state transition rejected: {0}")]
    State(String),
    /// I/O error.
    #[error("io: {0}")]
    Io(String),
    /// Cleanup could not be confirmed (e.g. destroy failed).
    #[error("cleanup unconfirmed: {0}")]
    CleanupUnconfirmed(String),
    /// The ChronoVM API key is missing or empty (setup-time failure).
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; free trial: curl -X POST https://chronovm.com/edge/v1/agent/trial)")]
    MissingApiKey,
    /// The HTTP client could not be constructed (setup-time failure).
    #[error("http client: {0}")]
    HttpSetup(String),
    /// A remote ChronoVM Edge request failed (transport or HTTP status).
    #[error("ChronoVM {operation} failed: {message}")]
    Http {
        /// The operation that failed, e.g. `create sandbox`.
        operation: &'static str,
        /// Transport or provider-level message.
        message: String,
    },
    /// A response payload was missing an expected field or failed to decode.
    #[error("ChronoVM {operation} response: {message}")]
    Decode {
        /// The operation that produced the bad payload.
        operation: &'static str,
        /// What went wrong decoding it.
        message: String,
    },
    /// The operation exceeded its wall-clock budget.
    #[error("timed out: {0}")]
    Timeout(String),
    /// A resource was temporarily unavailable.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// The request was denied by permissions.
    #[error("denied: {0}")]
    Denied(String),
}

impl Error {
    /// Classify this error into a coarse [`ErrorKind`] suitable for
    /// retry/backoff decisions in XERJ's indexing scheduler.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Invalid(_) | Self::MissingApiKey | Self::HttpSetup(_) => ErrorKind::Invalid,
            Self::Unsupported(_) => ErrorKind::Unsupported,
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

/// Coarse error classification for callers that want uniform retry/backoff
/// behaviour across the whole taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Malformed request or setup-time configuration error.
    Invalid,
    /// The operation is unsupported.
    Unsupported,
    /// Denied by permissions.
    Denied,
    /// A resource was temporarily unavailable.
    Unavailable,
    /// The operation failed.
    Failed,
    /// The operation timed out.
    Timeout,
    /// I/O failure.
    Io,
    /// Cleanup could not be confirmed.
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

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}
