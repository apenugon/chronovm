//! Error taxonomy for the Mesh-LLM ChronoVM plugin.

use thiserror::Error;

/// Errors that can arise while talking to the ChronoVM Edge REST API or
/// while validating/dispatching Mesh-LLM plugin tool calls.
#[derive(Debug, Error)]
pub enum ChronoVmError {
    /// The Mesh-LLM host invoked an operation this plugin does not expose.
    #[error("unknown operation: {0}")]
    UnknownOperation(String),

    /// A required argument was missing from a [`crate::plugin::ToolCallRequest`].
    #[error("missing required argument: {0}")]
    MissingArgument(String),

    /// An argument was present but had the wrong JSON type or an invalid value.
    #[error("invalid argument {name}: {reason}")]
    InvalidArgument { name: String, reason: String },

    /// The ChronoVM Edge API returned a non-success HTTP status.
    #[error("edge API error (HTTP {status}): {body}")]
    Api { status: u16, body: String },

    /// The Edge API responded successfully but the payload did not contain
    /// the expected field (e.g. missing `daemon.ckpt_id`).
    #[error("malformed edge response: {0}")]
    MalformedResponse(String),

    /// HTTP transport-level failure (DNS, connect, TLS, timeout).
    #[error("http transport error: {0}")]
    Transport(String),

    /// The plugin's internal HTTP client could not be constructed.
    #[error("http client setup error: {0}")]
    ClientSetup(String),

    /// A JSON serialization/deserialization failure inside the adapter.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// File content that could not be base64-encoded/decoded on the wire.
    #[error("base64 error: {0}")]
    Base64(#[from] base64::DecodeError),
}

impl ChronoVmError {
    /// Convenience constructor for [`ChronoVmError::Api`].
    pub fn api(status: u16, body: impl Into<String>) -> Self {
        Self::Api {
            status,
            body: body.into(),
        }
    }

    /// Convenience constructor for [`ChronoVmError::Transport`].
    pub fn transport(msg: impl std::fmt::Display) -> Self {
        Self::Transport(msg.to_string())
    }

    /// Convenience constructor for [`ChronoVmError::MissingArgument`].
    pub fn missing_arg(name: impl Into<String>) -> Self {
        Self::MissingArgument(name.into())
    }

    /// Convenience constructor for [`ChronoVmError::InvalidArgument`].
    pub fn invalid_arg(name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::InvalidArgument {
            name: name.into(),
            reason: reason.into(),
        }
    }
}

pub(crate) type Result<T> = std::result::Result<T, ChronoVmError>;