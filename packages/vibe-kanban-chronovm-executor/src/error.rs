// Errors raised by the Vibe Kanban ChronoVM executor.
use thiserror::Error;

use crate::client::API_KEY_ENV;

/// Errors surfaced by [`crate::executor::ChronoVmCodingAgentExecutor`] and the
/// underlying ChronoVM Edge REST client.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ExecutorError {
    /// The ChronoVM API key is missing or empty.
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly)")]
    MissingApiKey,

    /// The session was not found in the registry.
    #[error("session not found: {0}")]
    SessionNotFound(String),

    /// The HTTP client could not be constructed.
    #[error("http client: {0}")]
    HttpSetup(String),

    /// A remote ChronoVM Edge request failed.
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed.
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