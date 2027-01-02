//! Errors surfaced by the agentos ChronoVM host.
use thiserror::Error;

use crate::client::API_KEY_ENV;

/// Errors raised by [`crate::host::ChronoVmHostExecution`] and the underlying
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
    /// A context or execution id was unknown to this host.
    #[error("{operation} on unknown {kind}: {id}")]
    UnknownId {
        /// What operation failed.
        operation: &'static str,
        /// The kind of id, e.g. `context`.
        kind: &'static str,
        /// The offending id.
        id: String,
    },
    /// An execution was not started with stdin open.
    #[error("execution {execution_id} has no open stdin")]
    StdinClosed {
        /// The execution id whose stdin is closed.
        execution_id: String,
    },
}