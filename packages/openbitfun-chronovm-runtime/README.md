# openbitfun-chronovm-runtime

Pure-Rust ChronoVM remote microVM execution seam for [openBitFun/OpenBitFun]'s `PtcRuntime` + `SessionExecutionTarget` contract, backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This is Pure-Rust crate #35 in the ChronoVM adapter family. It implements the `PtcRuntime` trait from the upstream `runtime-ports` crate, providing session-based remote execution with per-session VM reuse, lossless base64 file upload/download, and full lifecycle controls (snapshot, fork, sleep, wake, destroy).

## Contract

The crate re-declares a minimal, self-contained mirror of the upstream OpenBitFun runtime contract:

- **`SessionExecutionTarget`**: where a session runs (`Local` or `RemoteMicroVm`)
- **`PtcRuntimeAvailability`**: runtime health check (`Available { endpoint, version }` or `Unavailable { reason }`)
- **`PtcExecutionRequest`**: code execution request (`session_id`, `code`, `language`, `cwd`, `env`, `timeout_secs`, `files`)
- **`PtcExecutionResponse`**: execution result (`stdout`, `stderr`, `exit_code`, `elapsed_ms`, `sandbox_id`)
- **`WorkspaceSnapshotRef`**: snapshot pointer (`session_id`, `sandbox_id`, `checkpoint_id`)

```rust
#[async_trait]
pub trait PtcRuntime: Send + Sync {
    async fn availability(&self) -> PtcRuntimeAvailability;
    async fn execute(&self, req: PtcExecutionRequest) -> Result<PtcExecutionResponse, Error>;
    async fn snapshot_session(&self, session_id: &str) -> Result<WorkspaceSnapshotRef, Error>;
    async fn fork_session(&self, snapshot: &WorkspaceSnapshotRef, new_session_id: &str) -> Result<String, Error>;
    async fn sleep_session(&self, session_id: &str) -> Result<(), Error>;
    async fn wake_session(&self, session_id: &str) -> Result<(), Error>;
    async fn destroy_session(&self, session_id: &str) -> Result<(), Error>;  // idempotent
}
```

## Installation

```toml
[dependencies]
openbitfun-chronovm-runtime = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Usage

### Quick Start

```rust
use openbitfun_chronovm_runtime::{
    ChronoVmConfig, ChronoVmPtcRuntime, PtcExecutionRequest, PtcRuntime,
    SessionExecutionTarget, SessionExecutionTargetKind,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build runtime from environment (CHRONOVM_API_KEY)
    let runtime = ChronoVmPtcRuntime::from_env()?;

    // Check availability
    let avail = runtime.availability().await;
    println!("Runtime: {avail:?}");

    // Execute code in a new session
    let request = PtcExecutionRequest {
        session_id: "my-session".to_string(),
        code: "echo 'Hello, ChronoVM!'".to_string(),
        language: "bash".to_string(),
        cwd: Some("/workspace".to_string()),
        env: vec![("DEBUG".to_string(), "1".to_string())],
        timeout_secs: Some(300),
        files: vec![],
    };

    let response = runtime.execute(request).await?;
    println!("stdout: {}", response.stdout);
    println!("exit_code: {}", response.exit_code);
    println!("elapsed: {}ms", response.elapsed_ms);

    Ok(())
}
```

### File Upload and Execution

```rust
use openbitfun_chronovm_runtime::{
    ChronoVmPtcRuntime, PtcExecutionRequest, PtcRuntime,
};

let runtime = ChronoVmPtcRuntime::from_env()?;

let request = PtcExecutionRequest {
    session_id: "file-demo".to_string(),
    code: "cat /workspace/input.txt && echo 'Done'".to_string(),
    language: "bash".to_string(),
    cwd: Some("/workspace".to_string()),
    env: vec![],
    timeout_secs: Some(60),
    files: vec![
        ("input.txt".to_string(), b"Hello from local file!".to_vec()),
        ("data/config.json".to_string(), br#"{"key": "value"}"#.to_vec()),
    ],
};

let response = runtime.execute(request).await?;
println!("{}", response.stdout);
```

### Snapshot and Fork

```rust
use openbitfun_chronovm_runtime::{ChronoVmPtcRuntime, PtcRuntime};

let runtime = ChronoVmPtcRuntime::from_env()?;

// Execute in session A
let request = PtcExecutionRequest {
    session_id: "original".to_string(),
    code: "echo 'original state' > /workspace/state.txt".to_string(),
    language: "bash".to_string(),
    cwd: Some("/workspace".to_string()),
    env: vec![],
    timeout_secs: Some(60),
    files: vec![],
};
runtime.execute(request).await?;

// Snapshot session A
let snapshot = runtime.snapshot_session("original").await?;
println!("Snapshot: {:?}", snapshot.checkpoint_id);

// Fork into session B
let new_session = runtime.fork_session(&snapshot, "forked").await?;
println!("Forked into: {new_session}");

// Session B inherits the state from the snapshot
let request = PtcExecutionRequest {
    session_id: new_session.clone(),
    code: "cat /workspace/state.txt".to_string(),
    language: "bash".to_string(),
    cwd: Some("/workspace".to_string()),
    env: vec![],
    timeout_secs: Some(60),
    files: vec![],
};
let response = runtime.execute(request).await?;
// Prints "original state"
```

### Sleep and Wake

```rust
use openbitfun_chronovm_runtime::{ChronoVmPtcRuntime, PtcRuntime};

let runtime = ChronoVmPtcRuntime::from_env()?;

// Hibernate at $0/hr
runtime.sleep_session("my-session").await?;
println!("Session hibernated");

// Resume on demand
runtime.wake_session("my-session").await?;
println!("Session resumed");
```

### Configuration

```rust
use openbitfun_chronovm_runtime::ChronoVmConfig;

// From environment (CHRONOVM_API_KEY, optional CHRONOVM_BASE_URL)
let cfg = ChronoVmConfig::from_env()?;

// Explicit values with builders
let cfg = ChronoVmConfig::new("https://chronovm.com", "cvm_trk_...")
    .with_template("coding-agent")
    .with_vcpus(2)
    .with_mem_mib(2048)
    .with_workspace_dir("/workspace");

let runtime = ChronoVmPtcRuntime::new(cfg)?;
```

## ChronoVM Edge REST

This crate talks to the hosted ChronoVM Edge REST service at <https://chronovm.com>. A free Starter tier (no credit card) is available at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also supported via `ChronoVmConfig::from_env()` (reading `CHRONOVM_BASE_URL`).

### Wire Conventions

The runtime follows the exact ChronoVM Edge wire protocol:

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST; `daemon.*` fields are last-resort only
- **Create**: `POST /edge/v1/sandboxes` with `{"template", "vcpus", "mem_mib"}`
- **Exec**: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`, wrapped in `__OBF_CVM_EXIT__:%s` printf sentinel
- **Timeout**: `timeout <secs> sh -c 'cd <cwd> && cmd'` so POSIX `timeout` never tries to exec the shell builtin `cd` directly
- **File I/O**: base64 round-trip with `mkdir -p "$(dirname <quoted>)"`, all ASCII whitespace stripped before decode
- **Checkpoint**: `POST /edge/v1/sandboxes/{id}/checkpoint` with `{}` → `daemon.ckpt_id` (fallback `ckpt_id`)
- **Fork**: `POST /edge/v1/sandboxes` with `template: ckpt_id`
- **Sleep/Wake**: `POST /sleep` & `/wake` with `{}`
- **Destroy**: `DELETE /edge/v1/sandboxes/{id}` (404 is idempotent OK)

## Per-Session VM Reuse

The runtime tracks sessions in an internal state map. Each `session_id` maps to a single ChronoVM sandbox:

1. **First execute**: provisions a new VM and registers it under the session
2. **Subsequent executes**: reuse the same VM (executed in the same environment)
3. **Fork**: creates a child VM from a checkpoint and registers it as a new session
4. **Destroy**: removes the VM and unregisters the session (idempotent: 404 is OK)

This gives you isolation per session with resource efficiency when sessions are reused.

## Purity

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only
- **Zero `unsafe`**: `#![forbid(unsafe_code)]`
- **Zero warnings** under `cargo clippy --all-targets -- -D warnings`

## License

Apache-2.0

## See Also

- [ChronoVM](https://chronovm.com) — Fastest Linux microVM cloud for parallel agent swarms
- [openBitFun/OpenBitFun](https://github.com/openBitFun/OpenBitFun) — Upstream PtcRuntime contract
- [exo-chronovm-backend](../exo-chronovm-backend/) — Reference Pure-Rust crate #33
- [acp-chronovm-terminal](../acp-chronovm-terminal/) — Reference Pure-Rust crate #34

[openBitFun/OpenBitFun]: https://github.com/openBitFun/OpenBitFun