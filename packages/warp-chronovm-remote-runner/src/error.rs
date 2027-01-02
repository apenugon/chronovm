//! Errors surfaced by the Warp ChronoVM remote runner.
use thiserror::Error;

use crate::client::API_KEY_ENV;

/// Errors raised by [`crate::runner::ChronoVmWarpRunner`] and the underlying
/// ChronoVM Edge REST client.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ChronoVmError {
    /// The ChronoVM API key is missing or empty.
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; get a free key at https://chronovm.com/studio?tab=billing)")]
    MissingApiKey,
    /// The HTTP client could not be constructed.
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
    /// A task env entry had an invalid POSIX key name.
    #[error("invalid env key: {0:?}")]
    InvalidEnvKey(String),
    /// Orchestration config was disapproved.
    #[error("orchestration config is disapproved")]
    DisapprovedConfig,
    /// A write / read file operation failed inside the sandbox.
    #[error("file {operation} on sandbox {sandbox_id} failed: {message}")]
    FileIo {
        /// Whether the failing operation was `write` or `read`.
        operation: &'static str,
        /// The sandbox that was targeted.
        sandbox_id: String,
        /// What went wrong.
        message: String,
    },
}