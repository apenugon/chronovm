//! Spice.ai `SpiceModelTool` + `SpiceToolCatalog` + `ToolAccess` contract types.
//!
//! This module re-declares a minimal, self-contained mirror of the upstream
//! Spice.ai tool seam from `crates/runtime/src/tools/mod.rs`, so downstream
//! code can depend on this single crate without pulling in the whole
//! `spiceai` workspace.
//!
//! ```ignore
//! #[derive(...)]
//! pub enum ToolAccess { ReadOnly, ReadWrite }
//!
//! #[async_trait]
//! pub trait SpiceModelTool: Send + Sync {
//!     fn name(&self) -> Cow<'_, str>;
//!     fn description(&self) -> Option<Cow<'_, str>>;
//!     fn parameters(&self) -> Option<serde_json::Value>;
//!     fn access(&self) -> ToolAccess;
//!     async fn run(&self, args: &str) -> Result<serde_json::Value, Box<dyn std::error::Error + Send + Sync>>;
//! }
//!
//! #[async_trait]
//! pub trait SpiceToolCatalog: Send + Sync {
//!     fn name(&self) -> &str;
//!     fn as_any(&self) -> &dyn std::any::Any;
//!     async fn all(&self) -> Vec<Arc<dyn SpiceModelTool>>;
//! }
//! ```

use std::borrow::Cow;
use std::sync::Arc;

use async_trait::async_trait;

/// Access level of a [`SpiceModelTool`], mirroring upstream
/// `ToolAccess`.
///
/// A `ReadOnly` tool only inspects state (e.g. reads a file), while a
/// `ReadWrite` tool mutates it (e.g. writes a file, creates/destroys a VM).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolAccess {
    /// Read-only tool (no side effects on the microVM state).
    ReadOnly,
    /// Read/write tool (mutates the microVM state).
    ReadWrite,
}

impl ToolAccess {
    /// Stable lowercase name matching the upstream wire form.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::ReadWrite => "read_write",
        }
    }
}

impl std::fmt::Display for ToolAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Spice.ai model tool seam, mirroring upstream `SpiceModelTool`.
///
/// Each ChronoVM tool implements this trait. `run` accepts a raw JSON string
/// (the model-supplied arguments) and returns a JSON value on success, or a
/// boxed `Send + Sync` error on failure — exactly the upstream signature.
#[async_trait]
pub trait SpiceModelTool: Send + Sync {
    /// The tool's canonical name (e.g. `chronovm_exec`).
    fn name(&self) -> Cow<'_, str>;

    /// A human-readable description for the model's tool list.
    fn description(&self) -> Option<Cow<'_, str>>;

    /// Optional JSON schema describing the tool's arguments.
    fn parameters(&self) -> Option<serde_json::Value>;

    /// The tool's access level.
    fn access(&self) -> ToolAccess;

    /// Run the tool with the given raw JSON `args`.
    ///
    /// # Errors
    ///
    /// Returns a boxed `Send + Sync` error on failure.
    async fn run(
        &self,
        args: &str,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error + Send + Sync>>;
}

/// Spice.ai tool catalog seam, mirroring upstream `SpiceToolCatalog`.
///
/// A catalog aggregates a set of [`SpiceModelTool`] implementations and hands
/// them back for model tool-calling rounds.
#[async_trait]
pub trait SpiceToolCatalog: Send + Sync {
    /// The catalog's name.
    fn name(&self) -> &str;

    /// Downcast hook (mirrors upstream `as_any`).
    fn as_any(&self) -> &dyn std::any::Any;

    /// Return every tool the catalog exposes.
    async fn all(&self) -> Vec<Arc<dyn SpiceModelTool>>;
}

/// Name of the Spice.ai ChronoVM tool catalog.
pub const CHRONOVM_TOOL_CATALOG_NAME: &str = "chronovm";

/// Return the Spice.ai ChronoVM tool catalog name.
#[must_use]
pub const fn chronovm_tool_catalog_name() -> &'static str {
    CHRONOVM_TOOL_CATALOG_NAME
}