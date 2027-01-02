# jj-chronovm-workspace

Pure-Rust community adapter crate for [jj-vcs/jj](https://github.com/jj-vcs/jj) (Jujutsu — Git-compatible DVCS written in Rust with first-class conflicts & operation log).

Clone & snapshot a warm `jj` repo workspace once inside a bare-metal AMD Zen 5 Linux 6.12 KVM microVM, fan out parallel isolated agent change-evaluation / test / rebase workspaces via Merkle CoW forks up to 32 vCPU without touching the developer laptop, and freeze idle workspaces at $0/hr.

## Quick Start

```rust,no_run
use jj_chronovm_workspace::{ChronoVmJjWorkspace, JjKvmWorkspace, JjOperation, JjTaskSpec, JjWorkspaceSpec};

# async fn demo() -> Result<(), jj_chronovm_workspace::Error> {
let runner = ChronoVmJjWorkspace::from_api_key("cvm_trk_...")?;

// Provision a microVM workspace
let ws = runner.provision_workspace(&JjWorkspaceSpec::new("my-repo", "/workspace")).await?;

// Run jj status
let outcome = runner.run_task("my-repo", &JjTaskSpec::new("s1", JjOperation::Status, "jj")).await?;
assert!(outcome.is_success());

// Snapshot & fanout parallel CoW branches
let snap = runner.snapshot_repo_workspace("my-repo", "ready").await?;
let report = runner.fanout_changes_cow("my-repo", &snap, &[
    JjTaskSpec::new("eval", JjOperation::EvalChange, "jj").with_revset("@"),
    JjTaskSpec::new("rebase", JjOperation::Rebase, "jj").with_destination_rev("main"),
]).await?;
assert!(report.all_passed());

// Freeze idle workspace at $0/hr
runner.freeze_workspace("my-repo").await?;
runner.destroy_all().await?;
# Ok(())
# }
```

## API

- **`ChronoVmEngine`** — ChronoVM Edge REST machinery (create, exec, file I/O, checkpoint, fork, sleep/wake, destroy)
- **`ChronoVmClient`** — Thin Bearer-auth HTTP transport (zero OpenSSL via `rustls-tls`)
- **`JjKvmWorkspace` trait / `ChronoVmJjWorkspace`** — Full workspace lifecycle:
  - `provision_workspace` — Create isolated KVM microVM
  - `sync_jj_config` — Write jj config into the VM
  - `read_workspace_file` — Read files via base64 transport
  - `run_task` — Execute `jj <subcommand>` with POSIX env + cwd
  - `snapshot_repo_workspace` — Merkle CoW checkpoint
  - `fanout_changes_cow` — N parallel CoW branches (up to 32 vCPU)
  - `freeze_workspace` / `wake_workspace` — $0/hr idle freeze
  - `destroy_workspace` / `destroy_all` — Idempotent teardown

## Domain Types

- **`JjWorkspaceSpec`** — workspace_id, workdir, template, vcpus, mem_mib, env_vars
- **`JjTaskSpec`** — job_id, operation, runner_cmd, revset, destination_rev, verify_cmd, ignore_working_copy, cwd, env, timeout_secs
- **`JjOperation`** — Status, Diff, Log, Rebase, EvalChange
- **`JjTaskOutcome`** — job_id, operation, workspace_id, sandbox_id, exit_code, stdout, stderr, duration_ms
- **`JjFanoutReport`** — checkpoint_id, outcomes, passed, failed
- **`build_jj_command`** — Safe POSIX quoting for `jj` + optional `&& verify_cmd`

## License

Apache-2.0

## ChronoVM

- [Documentation](https://chronovm.com)
- [Zero-signup trial key](https://chronovm.com/edge/v1/agent/trial)
- [MCP server](https://chronovm.com/mcp)