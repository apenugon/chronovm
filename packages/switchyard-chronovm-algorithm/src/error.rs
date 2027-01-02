//! Errors surfaced by the Switchyard ChronoVM routing algorithm.
use thiserror::Error;

use crate::client::API_KEY_ENV;

/// The error taxonomy of the Switchyard `Algorithm` routing contract.
///
/// Mirrors the upstream `Error` type used by the `route()` method in
/// `crates/libsy/src/core/algorithm.rs`, extended with ChronoVM-specific
/// setup and transport variants so callers can branch on the variant without
/// parsing message strings.
#[derive(Debug, Error)]
pub enum Error {
    /// The request was denied by policy or permissions.
    #[error("denied: {0}")]
    Denied(String),
    /// A required resource (session, candidate route, capacity) was unavailable.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// The request itself was malformed (empty prompt, no candidates, ...).
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// A sandbox lifecycle / exec operation failed inside the microVM.
    #[error("process failed: {0}")]
    Process(String),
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
    /// The routing attempt timed out overall (all candidates exhausted).
    #[error("routing timed out: {0}")]
    Timeout(String),
}

impl Error {
    /// Classify this error into a coarse kind suitable for retry decisions.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::MissingApiKey | Self::HttpSetup(_) | Self::InvalidRequest(_) => ErrorKind::Invalid,
            Self::Denied(_) => ErrorKind::Denied,
            Self::Unavailable(_) => ErrorKind::Unavailable,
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
}

impl std::fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid"),
            Self::Denied => f.write_str("denied"),
            Self::Unavailable => f.write_str("unavailable"),
            Self::Failed => f.write_str("failed"),
            Self::Timeout => f.write_str("timeout"),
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