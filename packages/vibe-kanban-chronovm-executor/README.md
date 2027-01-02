# vibe-kanban-chronovm-executor

Pure-Rust `StandardCodingAgentExecutor` adapter (Adapter #71) for [BloopAI/vibe-kanban](https://github.com/search?q=BloopAI%2Fvibe-kanban), backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

## Features

- **Session Fork**: Spawn follow-ups with Merkle CoW checkpoint branching
- **Instant Lifecycle**: 7.44 ms checkpoints, 11.45 ms CoW forks
- **Zero OpenSSL**: `rustls-tls` only
- **Zero `unsafe`**: `#![forbid(unsafe_code)]`
- **Full Edge REST**: create, exec, checkpoint, fork, sleep, wake, destroy

## Installation

```bash
cargo add vibe-kanban-chronovm-executor
```

Or add to `Cargo.toml`:

```toml
[dependencies]
vibe-kanban-chronovm-executor = "0.1"
```

## Quick Start

```rust
use std::path::Path;
use vibe_kanban_chronovm_executor::{
    ChronoVmCodingAgentExecutor, ChronoVmConfig, ExecutionEnv, StandardCodingAgentExecutor
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "cvm_your_key")?;
    let exec = ChronoVmCodingAgentExecutor::new(cfg)?;

    // Spawn a fresh session
    let env = ExecutionEnv::default();
    let session = exec
        .spawn(Path::new("/work"), "explain this codebase", &env)
        .await?;

    println!("Session: {}", session.session_id);
    println!("Output: {}", session.stdout);

    // Follow-up (reuses the sandbox)
    let follow = exec
        .spawn_follow_up(
            Path::new("/work"),
            "now write tests",
            &session.session_id,
            None,
            &env,
        )
        .await?;

    // Branch from a specific message (fork from checkpoint)
    let branched = exec
        .spawn_follow_up(
            Path::new("/work"),
            "try a different approach",
            &session.session_id,
            Some("msg-123"), // fork from this message's checkpoint
            &env,
        )
        .await?;

    // Lifecycle management
    exec.sleep_session(&session.session_id).await?;
    exec.wake_session(&session.session_id).await?;
    exec.destroy_session(&session.session_id).await?;

    Ok(())
}
```

## Configuration

Set environment variables:

```bash
export CHRONOVM_API_KEY="cvm_your_key"
export CHRONOVM_BASE_URL="https://chronovm.com"  # optional
export CHRONOVM_TEMPLATE="coding-agent"           # optional
export CHRONOVM_VCPUS="4"                         # optional
export CHRONOVM_MEM_MIB="4096"                    # optional
```

Or build manually:

```rust
let cfg = ChronoVmConfig {
    base_url: "https://chronovm.com".to_string(),
    api_key: "cvm_your_key".to_string(),
    template: "coding-agent".to_string(),
    vcpus: 4,
    mem_mib: 4096,
};
```

## API

### `StandardCodingAgentExecutor` trait

```rust
#[async_trait::async_trait]
pub trait StandardCodingAgentExecutor: Send + Sync {
    fn capabilities(&self) -> Vec<BaseAgentCapability>;
    fn apply_overrides(&mut self, config: &ExecutorConfig);
    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedSession, ExecutorError>;
    async fn spawn_follow_up(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: &str,
        reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedSession, ExecutorError>;
}
```

### Lifecycle methods

```rust
impl ChronoVmCodingAgentExecutor {
    async fn sleep_session(&self, session_id: &str) -> Result<(), ExecutorError>;
    async fn wake_session(&self, session_id: &str) -> Result<(), ExecutorError>;
    async fn destroy_session(&self, session_id: &str) -> Result<(), ExecutorError>;
    async fn destroy_all_sessions(&self) -> Result<(), ExecutorError>;
}
```

### File I/O

```rust
impl ChronoVmCodingAgentExecutor {
    async fn write_file(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &[u8],
    ) -> Result<(), ExecutorError>;
    async fn read_file(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, ExecutorError>;
    async fn read_file_str(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<String, ExecutorError>;
}
```

## ChronoVM Edge Wire Contract

- **Create**: `POST /edge/v1/sandboxes` with `{"template", "vcpus", "mem_mib"}`
- **Exec**: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`
- **Checkpoint**: `POST /edge/v1/sandboxes/{id}/checkpoint` with `{}`
- **Sleep**: `POST /edge/v1/sandboxes/{id}/sleep` with `{}`
- **Wake**: `POST /edge/v1/sandboxes/{id}/wake` with `{}`
- **Destroy**: `DELETE /edge/v1/sandboxes/{id}` (404 is idempotent OK)

### Sandbox ID Resolution

Always check top-level `vm_id` -> `sandbox_id` -> `id` FIRST. Fall back to `daemon.*` only if top-level is absent.

### Exec Framing

Commands are wrapped with the adapter's `__VK_CVM_EXIT__` sentinel:

```text
(export K='v'; cmd)
__rc=$?; printf '\n__VK_CVM_EXIT__:%s\n' "$__rc"
```

Both `__VK_CVM_EXIT__` and ChronoVM's `__CMD_DONE__` markers are stripped from output.

## Testing

```bash
cd packages/vibe-kanban-chronovm-executor
cargo test
cargo clippy --all-targets -- -D warnings
```

## License

MIT

## Links

- [ChronoVM](https://chronovm.com)
- [API Docs](https://chronovm.com/docs)
- [Vibe Kanban](https://github.com/search?q=BloopAI%2Fvibe-kanban)