# turborepo-chronovm-runner

**Pure-Rust community runner crate for [vercel/turborepo](https://github.com/vercel/turborepo)** — "The build system for coding agents": warm-snapshot a monorepo with `node_modules` + `.turbo` cache **once** in a bare-metal AMD Zen 5 Linux 6.12 KVM microVM, fan out parallel Turborepo package tasks or agent verification branches via Merkle CoW fork up to **32 vCPU**, and freeze warm caches at **`$0/hr`** between runs.

## Monorepo Warm-Cache CoW Architecture

A cold Turborepo run pays for `pnpm/npm install` + a full `turbo run build` every time. This crate moves that cost into a single warm microVM snapshot, then pays it **once**:

```mermaid
flowchart LR
    P["prepare_monorepo<br/>(install + warm .turbo once)"] --> S["snapshot_warm_cache<br/>(Merkle CoW checkpoint)"]
    S --> F1["CoW fork #1<br/>turbo test --filter=@acme/web"]
    S --> F2["CoW fork #2<br/>turbo lint --filter=@acme/api"]
    S --> FN["CoW fork #N<br/>(up to 32 vCPU burst)"]
    P -.->|"freeze_warm_cache ($0/hr)"| Z["sleep"] -.->|"wake_warm_cache"| P
```

1. **Warm once**: `prepare_monorepo` provisions one microVM; you sync lockfiles/manifests in (`put_workspace_file`, base64 transport) and run a full `turbo run build` to populate `.turbo` + `node_modules`.
2. **Snapshot**: `snapshot_warm_cache` captures a Merkle CoW checkpoint keyed by your lockfile hash (`TurboCacheSnapshot`).
3. **Fan out**: `fanout_tasks_cow` forks N isolated branches from the checkpoint — each on its own engine clone (`clone_for_parallel()`) so parallel branches never fight over registry locks — and registers every forked sandbox on the **parent engine** so exec/destroy resolve cleanly.
4. **Freeze**: `freeze_warm_cache` parks the warm VM at `$0/hr`; `wake_warm_cache` brings it back. Checkpoints persist independently.

## Quickstart

### Zero-Signup Trial Key (~7ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"turbo-agent","purpose":"monorepo"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
turborepo-chronovm-runner = { git = "https://github.com/apenugon/chronovm", package = "turborepo-chronovm-runner" }
tokio = { version = "1", features = ["full"] }
```

### Warm → Snapshot → Fanout

```rust,no_run
use turborepo_chronovm_runner::{
    ChronoVmTurboRunner, TurboRunner, TurboTaskSpec, TurboSizing,
    PrepareMonorepoRequest,
};

#[tokio::main]
async fn main() -> Result<(), turborepo_chronovm_runner::Error> {
    let runner = ChronoVmTurboRunner::from_api_key("cvm_trk_your_key")?;

    // Warm the monorepo once (provision + install + .turbo cache).
    runner
        .prepare_monorepo(&PrepareMonorepoRequest::new("acme-monorepo", "sha256:lockfile"))
        .await?;
    runner
        .put_workspace_file("acme-monorepo", "/workspace/package.json", b"{\"name\":\"acme\"}")
        .await?;

    // Run a package-filtered Turborepo task in the warm workspace.
    let outcome = runner
        .run_turbo_task(
            "acme-monorepo",
            &TurboTaskSpec::new("build")
                .with_filter("@acme/web")
                .with_env("NODE_ENV", "production")
                .with_timeout(600),
        )
        .await?;
    assert!(outcome.is_success());

    // Snapshot (Merkle CoW) and fan out parallel verification branches.
    let snapshot = runner.snapshot_warm_cache("acme-monorepo").await?;
    let report = runner
        .fanout_tasks_cow(
            &snapshot,
            &[
                TurboTaskSpec::new("test").with_filter("@acme/web"),
                TurboTaskSpec::new("lint").with_filter("@acme/api"),
            ],
            &TurboSizing { vcpus: 32, mem_mib: 8192 },
        )
        .await?;
    println!("{}/{} passed", report.passed, report.total());

    // Freeze at $0/hr between runs.
    runner.freeze_warm_cache("acme-monorepo").await?;

    // Tear down idempotently.
    runner.teardown_all().await?;
    Ok(())
}
```

## API

### `TurboRunner` Trait

```rust
#[async_trait]
pub trait TurboRunner: Send + Sync {
    async fn prepare_monorepo(&self, req: &PrepareMonorepoRequest) -> Result<TurboCacheSnapshot, Error>;
    async fn put_workspace_file(&self, workspace_id: &str, guest_path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn get_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;
    async fn run_turbo_task(&self, workspace_id: &str, spec: &TurboTaskSpec) -> Result<TurboTaskOutcome, Error>;
    async fn snapshot_warm_cache(&self, workspace_id: &str) -> Result<TurboCacheSnapshot, Error>;
    async fn fanout_tasks_cow(&self, snapshot: &TurboCacheSnapshot, tasks: &[TurboTaskSpec], sizing: &TurboSizing) -> Result<TurboFanoutReport, Error>;
    async fn freeze_warm_cache(&self, workspace_id: &str) -> Result<(), Error>;
    async fn wake_warm_cache(&self, workspace_id: &str) -> Result<(), Error>;
    async fn teardown_workspace(&self, workspace_id: &str) -> Result<(), Error>;
    async fn teardown_all(&self) -> Result<(), Error>;
}
```

Domain types:

- **`TurboTaskSpec`** — `package_filter` (→ `--filter=<pkg>`), `task_name`, `extra_args`, `cwd`, `env` (POSIX `export` wrapping), `timeout_secs`. `to_command()` generates `turbo run '<task>' --filter='<pkg>' ...` with strict POSIX quoting.
- **`TurboCacheSnapshot`** — `workspace_id`, `checkpoint_id`, `lockfile_hash` (cache-busting key; `matches_lockfile()` for warm-cache hits).
- **`TurboTaskOutcome`** — per-task result with `exit_code`, stripped `stdout`, `stderr`, `duration_ms`.
- **`TurboFanoutReport`** — `checkpoint_id`, `outcomes`, `passed`/`failed` tallies, `all_passed()`.
- **`ChronoVmEngine`** + **`ChronoVmConfig`** — the Edge REST machinery: sentinel-framed exit codes (`__TURBO_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `clone_for_parallel()` isolated-registry engine clones.

### Configuration

Environment variables:

- `CHRONOVM_API_KEY` — Bearer API key (required).
- `CHRONOVM_BASE_URL` — Override base URL (default: `https://chronovm.com`).
- `CHRONOVM_WORKSPACE_DIR` — Default workspace directory (default: `/workspace`).

## Live Tests

Two E2E tests cover the full lifecycle. Run them with a live ChronoVM API key:

```bash
export CHRONOVM_API_KEY="cvm_trk_your_key"
cargo test --test live_e2e -- --ignored
```

**Coverage:**
1. **`live_turborepo_full_lifecycle`**: `prepare_monorepo` → `put_workspace_file` → `run_turbo_task` (cwd + env, `.trim()`-style stdout/exit-code checks) → `get_workspace_file` (byte-exact roundtrip) → `snapshot_warm_cache` → 2x parallel CoW `fanout_tasks_cow` (32-vCPU sizing) → `freeze_warm_cache`/`wake_warm_cache` → idempotent `teardown_workspace` + `teardown_all`.
2. **`live_turborepo_idempotent_teardown_unknown_workspace`**: tearing down a workspace that was never prepared succeeds.

## Constraints

- **Pure Rust** (edition 2021, `#![forbid(unsafe_code)]`)
- **MIT license**
- **Zero OpenSSL** (`reqwest` with `rustls-tls`)
- **Zero `.unwrap()` / `.expect()`** in `src/`
- **100+ unit tests**: turbo command generation (`--filter=...`), validation, POSIX shell quoting & `export` env wrapping, sentinel extraction, base64 I/O, error mapping, config builders, serde roundtrips, report tallies, offline registry/runner behavior
- **1 `no_run` doc test** in `src/lib.rs`
- **2 live E2E tests** (`cargo test --test live_e2e -- --ignored`)

## Development

```bash
cd packages/turborepo-chronovm-runner
cargo clippy --all-targets -- -D warnings
cargo test
```

## Links

- [ChronoVM Homepage](https://chronovm.com)
- [Turborepo](https://github.com/vercel/turborepo)
- [GitHub Repository](https://github.com/apenugon/chronovm)