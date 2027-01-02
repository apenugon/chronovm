# pixi-chronovm-runner

Pure-Rust community adapter crate for [prefix-dev/pixi](https://github.com/prefix-dev/pixi) — the
fast, cross-platform Conda/PyPI package & environment manager.

Solve and warm a `pixi.toml`/`pixi.lock` environment **once** inside a bare-metal AMD Zen 5
Linux 6.12 KVM microVM on [ChronoVM](https://chronovm.com), snapshot the solved `.pixi/`
environment via Merkle CoW, fan out parallel `pixi run` tasks across environment/feature
matrices (up to 32 vCPU), and freeze warm workspaces at `$0/hr`.

## Install

```bash
cargo add pixi-chronovm-runner
```

## Quickstart

```rust,no_run
use pixi_chronovm_runner::{ChronoVmPixiRunner, PixiKvmRunner, PixiLockMode, PixiTaskSpec, PixiWorkspaceSpec};

# async fn demo() -> Result<(), pixi_chronovm_runner::Error> {
// Zero-signup trial key:
//   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//     -H "Content-Type: application/json" \
//     -d '{"agent_name":"pixi-tasks","purpose":"task-fanout"}'
let runner = ChronoVmPixiRunner::from_api_key("cvm_trk_demo_key")?;

// 1. Provision a hardware-isolated warm environment microVM.
runner.provision_workspace(&PixiWorkspaceSpec::new("pixi-dev", "/workspace")).await?;

// 2. Sync your pixi.toml.
runner.sync_pixi_toml("pixi-dev", r#"[workspace]
name = "my-project"
channels = ["conda-forge"]

[tasks]
test = "pytest"
"#).await?;

// 3. Solve + warm the environment once (pixi install).
runner.run_task("pixi-dev", &PixiTaskSpec::new("install", "pixi", "install").with_timeout(900)).await?;

// 4. Snapshot the warm .pixi/ environment via Merkle CoW.
let snap = runner.snapshot_env_workspace("pixi-dev", "after-warm").await?;

// 5. Fan out parallel pixi run tasks across the environment/feature matrix.
let report = runner.fanout_tasks_cow("pixi-dev", &snap, &[
    PixiTaskSpec::new("t-py311", "pixi", "test").with_environment("py311").with_lock_mode(PixiLockMode::Frozen),
    PixiTaskSpec::new("t-lint", "pixi", "lint"),
]).await?;
assert!(report.all_passed());

// 6. Freeze idle workspaces at $0/hr, wake on demand, tear down.
runner.freeze_workspace("pixi-dev").await?;
runner.wake_workspace("pixi-dev").await?;
runner.destroy_all().await?;
# Ok(())
# }
```

## Domain model

| Type | Purpose |
|---|---|
| `PixiWorkspaceSpec` | Workspace microVM spec: `workspace_id`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` |
| `PixiTaskSpec` | One `pixi run <task>` job: environment selector, `PixiLockMode`, extra args, manifest path, cwd, env, timeout |
| `PixiLockMode` | `Unlocked` / `Locked` (`--locked`, default) / `Frozen` (`--frozen`) lock-file behavior |
| `build_pixi_command` | Renders `pixi run --manifest-path … --environment … --locked/--frozen <task> -- <args>` with POSIX-safe quoting |
| `PixiTaskOutcome` | Per-task result: exit code, stdout/stderr, duration |
| `PixiWorkspaceSnapshot` | Merkle CoW checkpoint of the warm `.pixi/` environment + deterministic dedup cache key |
| `PixiFanoutReport` | Aggregated N-way CoW fanout report with `passed`/`failed` tally |
| `PixiKvmRunner` (trait) / `ChronoVmPixiRunner` | `provision_workspace`, `sync_pixi_toml`, `read_workspace_file`, `run_task`, `snapshot_env_workspace`, `fanout_tasks_cow`, `freeze_workspace` ($0/hr), `wake_workspace`, `destroy_workspace`, `destroy_all` |
| `ChronoVmEngine` / `ChronoVmClient` | Low-level Edge REST transport: create/exec/checkpoint/fork/sleep/wake/destroy with sentinel exit-code extraction and base64 file I/O |

## Why a microVM?

- **Hardware isolation** — untrusted contributors and platform-specific feature builds run
  in a real KVM, not a shared container.
- **Warm-once, fork-many** — `pixi install` solves the environment once; every subsequent
  task run forks the Merkle CoW snapshot (~11 ms) instead of re-solving.
- **$0/hr idle** — warm workspaces sleep when idle and wake on demand.
- **Zero OpenSSL** — `rustls-tls` only, `#![forbid(unsafe_code)]`, no `unsafe` anywhere.

## Testing

```bash
# Unit tests (offline):
cargo test

# Live E2E (needs a CHRONOVM_API_KEY; installs a pixi shim in the sandbox):
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

## License

MIT