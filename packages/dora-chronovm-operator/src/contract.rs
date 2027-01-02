//! Dora `DoraOperator` contract types.
//!
//! This module re-declares a minimal, self-contained mirror of the upstream
//! Dora operator seam from `apis/rust/operator/src/lib.rs`, so downstream
//! code can depend on this single crate without pulling in the whole `dora-rs/dora`
//! workspace.
//!
//! ```ignore
//! pub enum DoraStatus {
//!     Continue,
//!     Stop,
//!     StopAll,
//! }
//!
//! pub enum DoraEvent {
//!     Input { id: String, payload: serde_json::Value },
//!     InputClosed { id: String },
//!     Stop,
//!     Error(String),
//! }
//!
//! pub struct DoraOutput {
//!     pub id: String,
//!     pub payload: serde_json::Value,
//! }
//!
//! #[async_trait]
//! pub trait AsyncDoraOperator: Send + Sync {
//!     async fn on_event(&self, event: DoraEvent) -> Result<(DoraStatus, Vec<DoraOutput>), Error>;
//! }
//! ```

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Status returned by an operator after handling an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DoraStatus {
    /// The runtime keeps the operator subscribed; continue processing events.
    Continue,
    /// This operator is done; stop processing but let others continue.
    Stop,
    /// Stop all operators in the dataflow.
    StopAll,
}

/// Event sent to an operator when input arrives, input closes, or the
/// lifecycle changes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DoraEvent {
    /// An input message arrived on port `id`.
    Input {
        /// The input port identifier.
        id: String,
        /// The message payload (typically a JSON object describing the operation).
        payload: serde_json::Value,
    },
    /// The input port `id` was closed (e.g. upstream stopped).
    InputClosed {
        /// The input port identifier that closed.
        id: String,
    },
    /// A lifecycle Stop signal: tear down all managed sandboxes.
    Stop,
    /// An error was reported.
    Error(String),
}

/// An output message produced by an operator in response to an event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoraOutput {
    /// The output port identifier.
    pub id: String,
    /// The output payload.
    pub payload: serde_json::Value,
}

/// Error type returned from operator handlers.
#[derive(Debug, thiserror::Error)]
#[error("operator error: {0}")]
pub struct OperatorError(pub String);

impl OperatorError {
    /// Create a new operator error from any displayable value.
    #[must_use]
    pub fn new(msg: impl std::fmt::Display) -> Self {
        Self(msg.to_string())
    }
}

/// Asynchronous Dora operator trait, mirroring upstream `AsyncDoraOperator`.
///
/// Implementors handle events and return a tuple of (status, outputs).
#[async_trait]
pub trait AsyncDoraOperator: Send + Sync {
    /// Process an incoming event and return (status, outputs).
    ///
    /// # Errors
    ///
    /// Returns [`OperatorError`] on failure.
    async fn on_event(
        &self,
        event: DoraEvent,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError>;
}