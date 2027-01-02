//! NemoClaw Backend contract: `Row`, `Mutation`, and `Backend` trait.
//! Exact mirror of NVIDIA/NemoClaw's `crates/nemoclaw-backend/src/contract.rs`.

use std::collections::BTreeMap;

/// Row represents the state of a single resource after a mutation.
/// All keys are string-based for maximum flexibility.
pub type Row = BTreeMap<String, String>;

/// Error type for mutations (opaque string for now).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservationError {
    message: String,
}

impl ObservationError {
    #[must_use]
    pub fn new(msg: impl Into<String>) -> Self {
        Self { message: msg.into() }
    }

    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// Mutation represents the result of a reconcile operation.
/// It can be:
/// - Complete: `state = Some(Row), error = None`
/// - Failed: `state = None, error = Some(ObservationError)`
/// - Partial: `state = Some(Row), error = Some(ObservationError)` (e.g., VM created but post-op failed)
#[derive(Debug, Clone)]
pub struct Mutation {
    state: Option<Row>,
    error: Option<ObservationError>,
}

impl Mutation {
    /// Create a complete mutation (no error).
    #[must_use]
    pub fn complete(state: Row) -> Self {
        Self {
            state: Some(state),
            error: None,
        }
    }

    /// Create a failed mutation (no state).
    #[must_use]
    pub fn failed(error: ObservationError) -> Self {
        Self {
            state: None,
            error: Some(error),
        }
    }

    /// Create a partial mutation: state was established but a post-op failed.
    /// This is critical for the sandbox case where `vm_id` is known but a follow-up
    /// (e.g., sleep) fails — the vm_id binding must NEVER be hidden.
    #[must_use]
    pub fn partial(state: Row, error: ObservationError) -> Self {
        Self {
            state: Some(state),
            error: Some(error),
        }
    }

    /// Extract the state, if present.
    #[must_use]
    pub fn state(&self) -> Option<&Row> {
        self.state.as_ref()
    }

    /// Extract the error, if present.
    #[must_use]
    pub fn error(&self) -> Option<&ObservationError> {
        self.error.as_ref()
    }

    /// Destructure into (state, error).
    #[must_use]
    pub fn into_parts(self) -> (Option<Row>, Option<ObservationError>) {
        (self.state, self.error)
    }
}

/// Backend trait: implements the core reconciliation contract for a resource kind.
///
/// Each method returns a `Result<Mutation, Error>` where:
/// - `Ok(Mutation)`: the mutation completed (possibly with error in a partial).
/// - `Err(Error)`: a hard failure (transport, HTTP, decode).
///
/// The distinction matters for `ensure`: a failure in `ensure` means the VM was
/// never created (or the request failed before any state was bound). A `partial`
/// means the VM WAS created but a post-op (sleep, etc.) failed.
#[async_trait::async_trait]
pub trait Backend: Send + Sync {
    /// Plan validates the desired state and returns a normalized plan.
    /// Called before `ensure`/`update`/`remove`.
    async fn plan(
        &self,
        kind: &str,
        desired: &Row,
    ) -> Result<Row, crate::error::ChronoVmError>;

    /// Read the current state of a resource.
    /// Returns `Ok(None)` ONLY on authoritative absence (404/not found),
    /// `Ok(Some(row))` when the resource exists.
    async fn read(
        &self,
        kind: &str,
        prior: &Row,
    ) -> Result<Option<Row>, crate::error::ChronoVmError>;

    /// Ensure the resource exists (or transitions to a running state).
    /// If `desired["state"] == "sleeping"`, calls `/sleep` after creation and
    /// returns `Mutation::partial(row_with_vm_id, err)` on sleep failure so the
    /// `vm_id` binding is NEVER hidden.
    async fn ensure(
        &self,
        kind: &str,
        desired: &Row,
        prior: Option<&Row>,
    ) -> Result<Mutation, crate::error::ChronoVmError>;

    /// Update an existing resource (e.g., transition running <-> sleeping,
    /// or reconcile checkpoint/fork when `checkpoint_id` changes).
    async fn update(
        &self,
        kind: &str,
        desired: &Row,
        prior: &Row,
    ) -> Result<Mutation, crate::error::ChronoVmError>;

    /// Remove the resource. 404 is treated as idempotent success `Ok(())`.
    async fn remove(
        &self,
        kind: &str,
        current: &Row,
    ) -> Result<Mutation, crate::error::ChronoVmError>;
}