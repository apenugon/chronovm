//! The upstream `EricLBuehler/mistral.rs` Agent async tool-calling contract,
//! re-declared inline so downstream code can depend on this single crate
//! without pulling in the whole mistral.rs workspace.
//!
//! Mirrors `mistralrs/src/agent.rs`: [`CalledFunction`], [`ToolSpec`],
//! [`AsyncToolCallback`], [`ToolRegistration`], and the [`AgentToolkit`]
//! trait that [`ChronoVmAgentToolkit`](crate::toolkit::ChronoVmAgentToolkit)
//! implements via ChronoVM microVMs.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// The names of the 9 ChronoVM tools exposed by [`ChronoVmAgentToolkit`].
///
/// Returns a `&'static [&'static str]` in registration order.
#[must_use]
pub const fn tool_names() -> &'static [&'static str] {
    &[
        "chronovm_create_sandbox",
        "chronovm_exec",
        "chronovm_write_file",
        "chronovm_read_file",
        "chronovm_checkpoint",
        "chronovm_fork",
        "chronovm_sleep",
        "chronovm_wake",
        "chronovm_destroy",
    ]
}

/// A function call emitted by the LLM's tool-call parser.
///
/// Mirrors `mistralrs/src/agent.rs`:
///
/// ```ignore
/// pub struct CalledFunction {
///     pub name: String,
///     pub arguments: String,
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalledFunction {
    /// The tool name the model wants to invoke.
    pub name: String,
    /// JSON-serialized arguments for the tool.
    pub arguments: String,
}

impl CalledFunction {
    /// Create a new `CalledFunction`.
    #[must_use]
    pub fn new(name: impl Into<String>, arguments: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            arguments: arguments.into(),
        }
    }

    /// Parse the `arguments` field as a JSON value.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Decode`] when the arguments string is not valid JSON.
    pub fn parse_arguments(&self) -> Result<serde_json::Value, Error> {
        serde_json::from_str(&self.arguments).map_err(|e| Error::Decode {
            operation: "CalledFunction::parse_arguments".to_string(),
            message: format!("invalid arguments JSON: {e}"),
        })
    }
}

impl fmt::Display for CalledFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}({})", self.name, self.arguments)
    }
}

/// A tool specification: the name, description, and JSON Schema parameters
/// that the LLM sees when deciding which tool to call.
///
/// Mirrors `mistralrs/src/agent.rs`:
///
/// ```ignore
/// pub struct ToolSpec {
///     pub name: String,
///     pub description: String,
///     pub parameters: serde_json::Value,
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// The tool name the model invokes.
    pub name: String,
    /// Human-readable description shown to the model.
    pub description: String,
    /// JSON Schema describing the tool's parameters.
    pub parameters: serde_json::Value,
}

impl ToolSpec {
    /// Create a new `ToolSpec`.
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>, parameters: serde_json::Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters,
        }
    }
}

impl fmt::Display for ToolSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.name, self.description)
    }
}

/// The async tool callback type: a `Send + Sync` function that takes a
/// [`CalledFunction`] and returns a pinned, boxed future resolving to
/// `Result<String, Error>`.
///
/// Mirrors `mistralrs/src/agent.rs`:
///
/// ```ignore
/// pub type AsyncToolCallback = dyn Fn(CalledFunction)
///     -> Pin<Box<dyn Future<Output = Result<String, Error>> + Send>>
///     + Send + Sync;
/// ```
pub type AsyncToolCallback = dyn Fn(CalledFunction)
    -> Pin<Box<dyn Future<Output = Result<String, Error>> + Send>>
    + Send
    + Sync;

/// A tool registration: a [`ToolSpec`] paired with its [`AsyncToolCallback`].
///
/// Mirrors `mistralrs/src/agent.rs`:
///
/// ```ignore
/// pub struct ToolRegistration {
///     pub spec: ToolSpec,
///     pub callback: Arc<AsyncToolCallback>,
/// }
/// ```
#[derive(Clone)]
pub struct ToolRegistration {
    /// The tool specification exposed to the LLM.
    pub spec: ToolSpec,
    /// The async callback invoked when the model calls this tool.
    pub callback: Arc<AsyncToolCallback>,
}

impl fmt::Debug for ToolRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolRegistration")
            .field("spec", &self.spec)
            .field("callback", &"<AsyncToolCallback>")
            .finish()
    }
}

impl ToolRegistration {
    /// Create a new registration.
    #[must_use]
    pub fn new(
        spec: ToolSpec,
        callback: Arc<AsyncToolCallback>,
    ) -> Self {
        Self { spec, callback }
    }
}

/// The agent toolkit trait: any type that can register a set of
/// [`ToolRegistration`]s for use with `mistralrs::AgentBuilder`.
///
/// Object-safe (`dyn AgentToolkit`) and `Send + Sync` so a single toolkit
/// can be shared across async tasks.
pub trait AgentToolkit: Send + Sync {
    /// Return all tool registrations this toolkit exposes.
    ///
    /// The returned `Vec` is consumed by `mistralrs::AgentBuilder` to build
    /// the tool executor.
    fn register_all(&self) -> Vec<ToolRegistration>;

    /// Dispatch a [`CalledFunction`] to the matching tool callback by name.
    ///
    /// Returns the tool's output string, or an error if the tool name is
    /// unknown or the callback failed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] for an unknown tool name, or propagates
    /// whatever error the callback returns.
    fn dispatch(&self, call: CalledFunction) -> Result<String, Error>;
}

/// Helper: wrap a synchronous closure into an [`AsyncToolCallback`].
///
/// This is the primary way to build callbacks for the toolkit. The closure
/// must be `Send + Sync + 'static` and return a `Result<String, Error>`.
///
/// For truly async work, use [`async_tool_callback`] instead.
#[must_use]
pub fn sync_tool_callback<F>(f: F) -> Arc<AsyncToolCallback>
where
    F: Fn(CalledFunction) -> Result<String, Error> + Send + Sync + 'static,
{
    Arc::new(move |call: CalledFunction| {
        let result = f(call);
        Box::pin(async move { result }) as Pin<Box<dyn Future<Output = Result<String, Error>> + Send>>
    })
}

/// Helper: wrap an async closure into an [`AsyncToolCallback`].
///
/// The closure must be `Send + Sync + 'static` and return a future that
/// resolves to `Result<String, Error>`.
#[must_use]
pub fn async_tool_callback<F, Fut>(f: F) -> Arc<AsyncToolCallback>
where
    F: Fn(CalledFunction) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<String, Error>> + Send + 'static,
{
    Arc::new(move |call: CalledFunction| {
        let fut = f(call);
        Box::pin(fut) as Pin<Box<dyn Future<Output = Result<String, Error>> + Send>>
    })
}