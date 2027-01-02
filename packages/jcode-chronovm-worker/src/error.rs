//! Errors surfaced by the jcode ChronoVM worker.
use thiserror::Error;

use crate::client::API_KEY_ENV;

/// Errors raised by [`crate::worker::ChronoVmJcodeWorker`] and the underlying
/// ChronoVM Edge REST client.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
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
    /// An NDJSON request line could not be parsed.
    #[error("NDJSON protocol error: {0}")]
    Ndjson(String),
    /// An unknown worker request kind was received.
    #[error("unknown worker request kind: {0}")]
    UnknownRequestKind(String),
    /// A tool invocation failed.
    #[error("tool {tool} failed: {message}")]
    Tool {
        /// The tool that failed.
        tool: &'static str,
        /// What went wrong.
        message: String,
    },
    /// A file operation failed inside the sandbox.
    #[error("file {operation} on sandbox {sandbox_id} failed: {message}")]
    FileIo {
        /// Whether the failing operation was `write`, `read`, or `edit`.
        operation: &'static str,
        /// The sandbox that was targeted.
        sandbox_id: String,
        /// What went wrong.
        message: String,
    },
}