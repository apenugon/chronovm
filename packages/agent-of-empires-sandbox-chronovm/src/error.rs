// Errors surfaced by the ChronoVM-backed sandbox backend.
use thiserror::Error;

use crate::client::API_KEY_ENV;

/// Errors raised by [`crate::backend::ChronoVmSandboxBackend`] and the
/// underlying ChronoVM Edge REST client.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ChronoVmError {
    /// The ChronoVM API key is missing or empty.
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; get a free key at https://chronovm.com/studio?tab=billing)")]
    MissingApiKey,
    /// The launch payload was invalid (e.g. empty program path).
    #[error("invalid launch: {0}")]
    InvalidLaunch(String),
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
    /// The backend expected an active VM but none exists.
    #[error("no active sandbox (call run_launch() or create_sandbox() first)")]
    NoActiveSandbox,
}