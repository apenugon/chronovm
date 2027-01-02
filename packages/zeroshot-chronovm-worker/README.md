# zeroshot-chronovm-worker

Pure-Rust ChronoVM cluster worker backend for [the-open-engine/zeroshot](https://github.com/the-open-engine/zeroshot), implementing the exact `openengine.cluster/v6` remote hosted worker execution & artifact transport seam (`crates/openengine-cluster-protocol`) on top of **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This is **Pure-Rust crate #36** in the ChronoVM adapter family.

## Hosted Service Notice

This backend talks to the hosted ChronoVM Edge REST service at **<https://chronovm.com>**.

- **Free Starter tier** (no credit card): <https://chronovm.com/studio?tab=billing>
- **Autonomous agent trial** ($0.25 credit, 24h): `POST https://chronovm.com/edge/v1/agent/trial`
- **Self-hosted Edge**: set `CHRONOVM_BASE_URL` environment variable

## Installation

```toml
[dependencies]
zeroshot-chronovm-worker = { path = "../packages/zeroshot-chronovm-worker" }
```

Or from crates.io (when published):

```toml
[dependencies]
zeroshot-chronovm-worker = "0.1"
```

## Usage

```rust
use zeroshot_chronovm_worker::{
    contract::{ClusterWorkerBackend, WorkerSpec, RunRequest},
    ChronoVmWorkerBackend,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build backend from environment (CHRONOVM_API_KEY required)
    let backend = ChronoVmWorkerBackend::from_env()?;

    // Spawn a cluster worker
    let spec = WorkerSpec::new("my-worker")
        .with_workspace_dir("/workspace")
        .with_env("MY_VAR", "value");
    let handle = backend.spawn_worker(&spec).await?;

    // Write an artifact
    backend
        .put_artifact(&handle.worker_id, "/workspace/input.txt", b"hello")
        .await?;

    // Run a task
    let req = RunRequest::new(&handle.worker_id, "cat /workspace/input.txt")
        .with_timeout(60);
    let obs = backend.run_task(&req).await?;
    println!("exit: {}, stdout: {}", obs.exit_code, obs.stdout);

    // Checkpoint and fork
    let ckpt = backend.checkpoint_worker(&handle.worker_id).await?;
    let fork = backend.fork_worker(&ckpt, "forked-worker").await?;

    // Sleep/wake
    backend.sleep_worker(&handle.worker_id).await?;
    backend.wake_worker(&handle.worker_id).await?;

    // Terminate (idempotent)
    backend.terminate_worker(&handle.worker_id).await?;
    backend.terminate_worker(&fork.worker_id).await?;

    Ok(())
}
```

## Protocol Contract

Implements `openengine.cluster/v6` from `the-open-engine/zeroshot`:

- `PROTOCOL_NAME = "openengine.cluster"`
- `PROTOCOL_VERSION = "openengine.cluster/v6"`
- `PROTOCOL_BASE_PROFILE = "openengine.cluster/base/v1"`

### Types

| Type | Fields |
|------|--------|
| `WorkerSpec` | `worker_id`, `template`, `vcpus`, `mem_mib`, `workspace_dir`, `env` |
| `WorkerHandle` | `worker_id`, `sandbox_id`, `protocol_version`, `state` |
| `RunRequest` | `worker_id`, `command`, `cwd`, `env`, `timeout_secs`, `artifacts_in` |
| `RunObservation` | `worker_id`, `sandbox_id`, `stdout`, `stderr`, `exit_code`, `elapsed_ms`, `artifacts_out` |
| `ArtifactEntry` | `path`, `bytes_base64` |
| `CheckpointHandle` | `worker_id`, `sandbox_id`, `checkpoint_id` |

### Trait

```rust
#[async_trait]
pub trait ClusterWorkerBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;
    async fn spawn_worker(&self, spec: &WorkerSpec) -> Result<WorkerHandle, Error>;
    async fn run_task(&self, req: &RunRequest) -> Result<RunObservation, Error>;
    async fn put_artifact(&self, worker_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn get_artifact(&self, worker_id: &str, path: &str) -> Result<Vec<u8>, Error>;
    async fn checkpoint_worker(&self, worker_id: &str) -> Result<CheckpointHandle, Error>;
    async fn fork_worker(&self, checkpoint: &CheckpointHandle, new_worker_id: &str) -> Result<WorkerHandle, Error>;
    async fn sleep_worker(&self, worker_id: &str) -> Result<(), Error>;
    async fn wake_worker(&self, worker_id: &str) -> Result<(), Error>;
    async fn terminate_worker(&self, worker_id: &str) -> Result<(), Error>;
}
```

## ChronoVM Edge REST

| Method | Path | Purpose |
|--------|------|---------|
| `POST` | `/edge/v1/sandboxes` | Create sandbox (`{"template","vcpus","mem_mib"}`) |
| `POST` | `/edge/v1/sandboxes/{id}/exec` | Run command (`{"command": "..."}`) |
| `POST` | `/edge/v1/sandboxes/{id}/checkpoint` | Merkle CoW checkpoint (body `{}`) |
| `POST` | `/edge/v1/sandboxes/{id}/sleep` | Hibernate at $0/hr (body `{}`) |
| `POST` | `/edge/v1/sandboxes/{id}/wake` | Resume (body `{}`) |
| `DELETE` | `/edge/v1/sandboxes/{id}` | Destroy (404 is idempotent OK) |

## Wire Conventions

1. **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST; `daemon.*` is last-resort fallback.
2. **Exec framing**: `__ZS_CVM_EXIT__:%s` sentinel footer with `%s` and `"$__rc"` as separate argv.
3. **Timeout wrapping**: `timeout <secs> sh -c '<cd && cmd>'` so POSIX `timeout` never execs the `cd` builtin.
4. **File I/O**: base64 round-trip with `mkdir -p "$(dirname ...)"`, all ASCII whitespace stripped before decode.
5. **No lock across `.await`**: state snapshotted and guard dropped before every remote call.

## Purity Guarantees

- **Zero OpenSSL**: `reqwest` built with `rustls-tls` only.
- **Zero `unsafe`**: `#![forbid(unsafe_code)]` (not even in tests).
- **Zero warnings**: `cargo clippy --all-targets -- -D warnings` passes clean.

## Testing

```bash
# Unit tests (40+ tests, no API key needed)
cargo test

# Live E2E (requires CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored --nocapture

# Lint
cargo clippy --all-targets -- -D warnings
```

## License

Apache-2.0

## Repository

<https://github.com/apenugon/chronovm>