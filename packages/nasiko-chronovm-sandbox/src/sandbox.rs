// The Nasiko `Sandbox` trait and its ChronoVM-backed implementation.
//
// Mirrors the exact trait contract declared in
// `Nasiko-Labs/nasiko/agents/coding/src/sandbox/mod.rs`:
//
// ```ignore
// pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
//
// pub struct ExecResult {
//     pub stdout: String,
//     pub stderr: String,
//     pub exit_code: i32,
// }
//
// pub trait Sandbox: Send + Sync {
//     fn read_file<'a>(&'a self, path: &'a str, range: Option<(usize, usize)>) -> BoxFuture<'a, Result<String, String>>;
//     fn read_file_raw<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<String, String>>;
//     fn write_file<'a>(&'a self, path: &'a str, content: &'a str) -> BoxFuture<'a, Result<(), String>>;
//     fn list_dir<'a>(&'a self, path: &'a str, depth: Option<usize>) -> BoxFuture<'a, Result<String, String>>;
//     fn exec<'a>(&'a self, command: &'a str, timeout_s: Option<u64>) -> BoxFuture<'a, Result<ExecResult, String>>;
// }
// ```
//
// [`ChronoVmSandbox`] is a thin wrapper around [`ChronoVmSandboxManager`]
// that implements the trait and adds ChronoVM superpowers:
// [`checkpoint`](ChronoVmSandbox::checkpoint),
// [`fork_from_checkpoint`](ChronoVmSandbox::fork_from_checkpoint),
// [`sleep`](ChronoVmSandbox::sleep), [`wake`](ChronoVmSandbox::wake),
// [`destroy`](ChronoVmSandbox::destroy).

use std::future::Future;
use std::pin::Pin;

use crate::client::ChronoVmConfig;
use crate::error::ChronoVmError;
use crate::manager::ChronoVmSandboxManager;

/// A boxed, object-safe future alias used by the [`Sandbox`] trait.
///
/// Mirrors `Nasiko-Labs/nasiko`'s `BoxFuture` type alias exactly.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The result of a command execution, mirroring nasiko's `ExecResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecResult {
    /// Captured standard output (sentinels stripped, trailing newline
    /// preserved when present).
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
    /// Process exit code. `0` means success; the `__NASIKO_CVM_EXIT__`
    /// sentinel (or `__CMD_DONE__` fallback) carries the real code.
    pub exit_code: i32,
}

/// The Nasiko `Sandbox` trait (remote mode, `SANDBOX_MODE=remote`).
///
/// Implementors provide file I/O and command execution inside an isolated
/// sandbox. All paths are interpreted relative to the sandbox's workspace
/// root; `..` traversal that escapes the root is rejected.
///
/// This trait is object-safe (`dyn Sandbox`) and `Send + Sync` so a single
/// sandbox can be shared across async tasks.
pub trait Sandbox: Send + Sync {
    /// Read a file, optionally applying a 1-based inclusive line range.
    ///
    /// When `range` is `Some((start, end))`, the output uses Nasiko's
    /// display format `N: line` (one line per selected line, with the
    /// 1-based line number prefix). When `None`, the full content is
    /// returned verbatim (same as [`read_file_raw`]).
    ///
    /// # Contract
    ///
    /// - `path` is relative to the workspace root; `..` escaping the root
    ///   is rejected with a descriptive `String` error.
    /// - `start` and `end` are 1-based and inclusive.
    /// - `start == 0` or `end == 0` is an error.
    /// - `start > end` is an error.
    /// - `end` beyond the file length is an error.
    fn read_file<'a>(&'a self, path: &'a str, range: Option<(usize, usize)>) -> BoxFuture<'a, Result<String, String>>;

    /// Read a file verbatim (no line numbers, no range).
    ///
    /// Equivalent to [`read_file`](Sandbox::read_file) with `range = None`.
    fn read_file_raw<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<String, String>>;

    /// Write a UTF-8 string to a file, creating the parent directory tree
    /// if needed.
    ///
    /// # Contract
    ///
    /// - `path` is relative to the workspace root.
    /// - The payload is base64-encoded on the wire (lossless for tabs,
    ///   NULs, and non-ASCII UTF-8).
    fn write_file<'a>(&'a self, path: &'a str, content: &'a str) -> BoxFuture<'a, Result<(), String>>;

    /// List directory contents recursively up to `depth` levels, returning
    /// relative paths (one per line, sorted).
    ///
    /// # Contract
    ///
    /// - `path` is relative to the workspace root (use `""` or `"."` for
    ///   the root itself).
    /// - `depth = Some(d)` limits to `d` levels below `path`.
    /// - `depth = None` means unlimited.
    /// - The root itself is excluded from the output.
    fn list_dir<'a>(&'a self, path: &'a str, depth: Option<usize>) -> BoxFuture<'a, Result<String, String>>;

    /// Execute a shell command inside the sandbox.
    ///
    /// # Contract
    ///
    /// - `command` is run as a POSIX shell command string.
    /// - `timeout_s = Some(secs)` applies `timeout <secs>` BEFORE `cd <cwd>
    ///   && ...` so `timeout` never tries to exec the shell builtin `cd`.
    /// - The exit code is extracted from the `__NASIKO_CVM_EXIT__` sentinel
    ///   (with `__CMD_DONE__` fallback and `daemon.exit_code` as last resort).
    fn exec<'a>(&'a self, command: &'a str, timeout_s: Option<u64>) -> BoxFuture<'a, Result<ExecResult, String>>;
}

/// ChronoVM-backed implementation of the [`Sandbox`] trait.
///
/// Wraps a [`ChronoVmSandboxManager`] and delegates all trait methods to it,
/// adding workspace path-traversal rejection and ChronoVM superpowers.
pub struct ChronoVmSandbox {
    mgr: ChronoVmSandboxManager,
}

impl ChronoVmSandbox {
    /// Build a `ChronoVmSandbox` from an explicit manager.
    pub fn new(mgr: ChronoVmSandboxManager) -> Self {
        Self { mgr }
    }

    /// Build a `ChronoVmSandbox` from environment variables
    /// (`CHRONOVM_API_KEY`, `CHRONOVM_BASE_URL`, `CHRONOVM_TEMPLATE`,
    /// `CHRONOVM_WORKSPACE_DIR`).
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ChronoVmError> {
        Ok(Self {
            mgr: ChronoVmSandboxManager::from_env()?,
        })
    }

    /// Build a `ChronoVmSandbox` with an explicit API key, using all other
    /// defaults (useful for live tests that read the key from the
    /// environment).
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: String) -> Result<Self, ChronoVmError> {
        let cfg = ChronoVmConfig::new(crate::client::DEFAULT_BASE_URL, api_key);
        Ok(Self {
            mgr: ChronoVmSandboxManager::new(cfg)?,
        })
    }

    /// Access the underlying manager (for advanced use and tests).
    #[must_use]
    pub fn manager(&self) -> &ChronoVmSandboxManager {
        &self.mgr
    }

    /// Take a Merkle CoW checkpoint of the active sandbox and return its id.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmError::Decode`] on missing checkpoint id.
    pub async fn checkpoint(&self) -> Result<String, ChronoVmError> {
        self.mgr.checkpoint().await
    }

    /// Fork a new microVM from a checkpoint id.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmError::Decode`] on missing sandbox id.
    pub async fn fork_from_checkpoint(
        &self,
        ckpt_id: &str,
    ) -> Result<String, ChronoVmError> {
        let cfg = self.mgr.config();
        self.mgr
            .fork_from_checkpoint(ckpt_id, cfg.vcpus, cfg.mem_mib)
            .await
    }

    /// Hibernate the active sandbox at `$0/hr`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep(&self) -> Result<(), ChronoVmError> {
        self.mgr.sleep().await
    }

    /// Wake the active sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake(&self) -> Result<(), ChronoVmError> {
        self.mgr.wake().await
    }

    /// Destroy the currently-active sandbox (if any) and clear the cache.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP errors.
    pub async fn destroy(&self) -> Result<bool, ChronoVmError> {
        self.mgr.destroy_active().await
    }

    /// Resolve a relative path against the workspace root.
    fn resolve_path(&self, path: &str) -> Result<String, String> {
        self.mgr
            .resolve_workspace_path(path)
            .map_err(|e| e.to_string())
    }
}

impl Sandbox for ChronoVmSandbox {
    fn read_file<'a>(&'a self, path: &'a str, range: Option<(usize, usize)>) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let resolved = self.resolve_path(path)?;
            self.mgr
                .read_file_range(&resolved, range)
                .await
                .map_err(|e| e.into_string())
        })
    }

    fn read_file_raw<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let resolved = self.resolve_path(path)?;
            self.mgr
                .read_file_str(&resolved)
                .await
                .map_err(|e| e.into_string())
        })
    }

    fn write_file<'a>(&'a self, path: &'a str, content: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let resolved = self.resolve_path(path)?;
            self.mgr
                .write_file_str(&resolved, content)
                .await
                .map_err(|e| e.into_string())
        })
    }

    fn list_dir<'a>(&'a self, path: &'a str, depth: Option<usize>) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            let resolved = self.resolve_path(path)?;
            self.mgr
                .list_dir(&resolved, depth)
                .await
                .map_err(|e| e.into_string())
        })
    }

    fn exec<'a>(&'a self, command: &'a str, timeout_s: Option<u64>) -> BoxFuture<'a, Result<ExecResult, String>> {
        Box::pin(async move {
            let mut cmd = command.to_string();
            if let Some(secs) = timeout_s {
                // `timeout <secs>` BEFORE `cd` so it never tries to exec the
                // shell builtin `cd`.
                cmd = format!("timeout {secs} {cmd}");
            }
            self.mgr.exec(&cmd).await.map_err(|e| e.into_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_result_equality() {
        let a = ExecResult {
            stdout: "hi\n".to_string(),
            stderr: String::new(),
            exit_code: 0,
        };
        let b = ExecResult {
            stdout: "hi\n".to_string(),
            stderr: String::new(),
            exit_code: 0,
        };
        assert_eq!(a, b);
    }

    #[test]
    fn box_future_is_object_safe() {
        fn _assert_send_sync<T: Send + Sync>() {}
        _assert_send_sync::<ExecResult>();
        // The trait itself must be object-safe.
        fn _assert_object_safe(_: &dyn Sandbox) {}
    }
}