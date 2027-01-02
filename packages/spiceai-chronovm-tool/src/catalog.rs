//! [`ChronoVmToolCatalog`]: the Spice.ai `SpiceToolCatalog` implementation
//! that exposes the nine ChronoVM [`SpiceModelTool`] tools.

use std::any::Any;
use std::sync::Arc;

use async_trait::async_trait;

use crate::contract::{SpiceModelTool, SpiceToolCatalog, CHRONOVM_TOOL_CATALOG_NAME};
use crate::engine::ChronoVmEngine;
use crate::error::Error;
use crate::tools::{
    CheckpointTool, CreateSandboxTool, DestroyTool, ExecTool, ForkTool, ReadFileTool, SleepTool,
    WakeTool, WriteFileTool,
};

/// Spice.ai tool catalog backed by ChronoVM microVMs.
///
/// Holds a single shared [`ChronoVmEngine`] and hands back nine
/// [`SpiceModelTool`] instances, all sharing that engine's HTTP client and
/// sandbox registry.
pub struct ChronoVmToolCatalog {
    engine: Arc<ChronoVmEngine>,
}

impl ChronoVmToolCatalog {
    /// Build a catalog from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }

    /// Build a catalog from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmEngine::from_env`].
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self::new(Arc::new(ChronoVmEngine::from_env()?)))
    }

    /// Build a catalog with an explicit API key and the default base URL.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmEngine::from_api_key`].
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(Arc::new(ChronoVmEngine::from_api_key(api_key)?)))
    }

    /// Access the underlying engine.
    #[must_use]
    pub fn engine(&self) -> &Arc<ChronoVmEngine> {
        &self.engine
    }

    /// Build the nine ChronoVM tools sharing this catalog's engine.
    #[must_use]
    pub fn build_tools(&self) -> Vec<Arc<dyn SpiceModelTool>> {
        let e = self.engine.clone();
        vec![
            Arc::new(CreateSandboxTool::new(e.clone())),
            Arc::new(ExecTool::new(e.clone())),
            Arc::new(WriteFileTool::new(e.clone())),
            Arc::new(ReadFileTool::new(e.clone())),
            Arc::new(CheckpointTool::new(e.clone())),
            Arc::new(ForkTool::new(e.clone())),
            Arc::new(SleepTool::new(e.clone())),
            Arc::new(WakeTool::new(e.clone())),
            Arc::new(DestroyTool::new(e)),
        ]
    }
}

#[async_trait]
impl SpiceToolCatalog for ChronoVmToolCatalog {
    fn name(&self) -> &str {
        CHRONOVM_TOOL_CATALOG_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    async fn all(&self) -> Vec<Arc<dyn SpiceModelTool>> {
        self.build_tools()
    }
}

/// Compile-time proof that the catalog is object-safe, `Send + Sync`, and
/// implements the contract. Costs nothing at runtime and fails the build
/// (not a test) if the trait drifts.
#[allow(dead_code, unreachable_code)]
mod type_assertions {
    use super::*;

    /// Generic bound check: proves every `T: SpiceToolCatalog` is usable as a
    /// `&dyn SpiceToolCatalog` and is `Send + Sync`.
    #[allow(dead_code)]
    fn assert_bounds<T: SpiceToolCatalog + Send + Sync>(_: &T, _: &dyn SpiceToolCatalog) {}

    fn _object_safe(_: &dyn SpiceToolCatalog) {}
}