# openhuman-chronovm-sandbox

**Pure-Rust community adapter crate for [tinyhumansai/openhuman](https://github.com/tinyhumansai/openhuman)** (MIT): a high-density open-source Rust agent harness that offloads untrusted skills, burst builds, or browser tasks off a lightweight VPS into isolated bare-metal Linux 6.12 KVM microVMs on ChronoVM — with Merkle CoW swarm fanout for parallel skill trials and `$0/hr` sleep between agent heartbeats.

## Overview

OpenHuman agents frequently need to run code they don't fully trust (community skills), do CPU-heavy burst builds, or drive headless browsers. This crate lets the OpenHuman harness:

1. **Route** each skill deterministically with `SkillIsolationPolicy` — lightweight trusted skills stay on the VPS; untrusted skills, burst builds, browser tasks, and heavy workloads offload to KVM microVMs with an exact `OffloadReason`.
2. **Execute** offloaded skills in hardware-isolated Linux 6.12 KVM microVMs on bare-metal AMD EPYC Turin (Zen 5, 96 physical cores).
3. **Fan out** parallel skill trials from a single Merkle CoW checkpoint (sub-10 ms fork) for multi-agent evaluation.
4. **Park** idle sandboxes at `$0/hr` between heartbeats and wake them in milliseconds.

### Key Features

- **Deterministic routing**: `SkillIsolationPolicy::decide()` is pure — same skill + policy always yields the same `OffloadDecision` and `OffloadReason`.
- **Full sandbox lifecycle**: create / upload / download / exec / checkpoint / fork / sleep / wake / idempotent destroy.
- **Structured outcomes**: `SkillRunOutcome` carries exit code, clean stdout, stderr, and any captured checkpoint id.
- **Merkle CoW fanout**: `fanout_parallel()` runs N skill trials per branch on isolated engine clones; branch failures never abort the swarm.
- **Zero OpenSSL**: `rustls-tls` only. **Zero unsafe**: `#![forbid(unsafe_code)]`. **Zero `unwrap()`/`expect()`** in `src/`.

## Installation

```bash
cargo add openhuman-chronovm-sandbox
```

Or in `Cargo.toml`:

```toml
[dependencies]
openhuman-chronovm-sandbox = "0.1"
```

## Quick Start

### Zero-Signup Trial API Key

Provision a live 24h scoped trial key with ~30+ real KVM microVM runs (1 concurrent 2-vCPU / 2-GiB VM):

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"openhuman-agent","purpose":"skill-offload"}'
```

### Routing + Offloading a Skill

```rust
use openhuman_chronovm_sandbox::{
    ChronoVmOpenHumanSandbox, OpenHumanSandbox, SkillDescriptor, SkillIsolationPolicy,
    SkillSandboxSpec,
};

#[tokio::main]
async fn main() -> Result<(), openhuman_chronovm_sandbox::Error> {
    let sandbox = ChronoVmOpenHumanSandbox::from_api_key("cvm_trk_your_key")?;

    // 1. Route the skill.
    let policy = SkillIsolationPolicy::default();
    let skill = SkillDescriptor {
        name: "community-web-scraper".to_string(),
        trust_tier: 80, // untrusted community skill
        requires_isolation: false,
        is_burst_build: false,
        is_browser_task: true,
        estimated_runtime_secs: 5,
        min_vcpus: 1,
        min_mem_mib: 1024,
    };
    let decision = policy.decide(&skill);
    assert!(decision.should_offload()); // -> ChronoVmKvm / browser_task

    // 2. Provision a KVM microVM sandbox for the trial.
    let spec = SkillSandboxSpec::from_decision("scraper-trial-1", &decision);
    sandbox.create_skill_sandbox(&spec).await?;

    // 3. Upload the skill payload and run it.
    sandbox
        .upload_file("scraper-trial-1", "/workspace/skill.py", b"print('ok')")
        .await?;
    let outcome = sandbox
        .run_skill("scraper-trial-1", "python3 /workspace/skill.py", Some("/workspace"), Some(30))
        .await?;
    assert!(outcome.is_success());

    // 4. Fan out 2 parallel trials from one Merkle CoW checkpoint.
    let ckpt_id = sandbox.checkpoint("scraper-trial-1").await?;
    let mut set = sandbox.fanout_parallel(
        &ckpt_id,
        &["scraper-trial-2".to_string(), "scraper-trial-3".to_string()],
        "python3 /workspace/skill.py",
        2, 2048, Some(30),
    );
    while let Some(branch) = set.join_next().await {
        let b = branch?;
        assert!(b.is_success());
    }

    // 5. Park at $0/hr between heartbeats, then tear down.
    sandbox.sleep("scraper-trial-1").await?;
    sandbox.wake("scraper-trial-1").await?;
    sandbox.destroy("scraper-trial-1").await?;
    sandbox.destroy("scraper-trial-2").await?;
    sandbox.destroy("scraper-trial-3").await?;
    Ok(())
}
```

## Skill Routing

`SkillIsolationPolicy::decide()` reason priority (first match wins):

| Priority | Condition | `OffloadReason` |
|---|---|---|
| 1 | `requires_isolation` flag set (policy-enabled) | `RequiresIsolation` |
| 2 | `trust_tier >= offload_at_or_above_trust_tier` | `UntrustedSkill` |
| 3 | `is_burst_build` (policy-enabled) | `BurstBuild` |
| 4 | `is_browser_task` (policy-enabled) | `BrowserTask` |
| 5 | `min_vcpus > max_local_vcpus` (when ceiling > 0) | `ExplicitPolicy` |
| 6 | `estimated_runtime_secs > max_local_runtime_secs` | `RuntimeExceeded` |
| — | none of the above | stays `LocalVps` / `StaysLocal` |

Convenience policies: `SkillIsolationPolicy::never_offload()` (everything local) and `SkillIsolationPolicy::always_offload()`.

## API

### `OpenHumanSandbox` Trait

```rust
#[async_trait]
pub trait OpenHumanSandbox: Send + Sync {
    async fn create_skill_sandbox(&self, spec: &SkillSandboxSpec) -> Result<String, Error>;
    async fn upload_file(&self, trial_name: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn download_file(&self, trial_name: &str, path: &str) -> Result<Vec<u8>, Error>;
    async fn run_skill(&self, trial_name: &str, command: &str, cwd: Option<&str>, timeout_secs: Option<u64>) -> Result<SkillRunOutcome, Error>;
    async fn checkpoint(&self, trial_name: &str) -> Result<String, Error>;
    async fn fork_from_checkpoint(&self, ckpt_id: &str, new_trial_name: &str, vcpus: u32, mem_mib: u32) -> Result<String, Error>;
    async fn sleep(&self, trial_name: &str) -> Result<(), Error>;
    async fn wake(&self, trial_name: &str) -> Result<(), Error>;
    async fn destroy(&self, trial_name: &str) -> Result<(), Error>;
}
```

`ChronoVmOpenHumanSandbox` is the concrete implementation; extra conveniences include `run_skill_trial()`, `fanout_parallel()`, `last_checkpoint_id()`, and `teardown_all()`. `ChronoVmEngine` (exposed via `sandbox.engine()`) provides the raw REST surface.

## Configuration

Environment variables:

- `CHRONOVM_API_KEY` — Bearer API key (required).
- `CHRONOVM_BASE_URL` — Override base URL (default: `https://chronovm.com`).
- `CHRONOVM_WORKSPACE_DIR` — Default workspace directory (default: `/workspace`).

```rust
let sandbox = ChronoVmOpenHumanSandbox::new(ChronoVmEngine::from_env()?);
```

## Architecture

```mermaid
flowchart LR
    skill["OpenHuman skill"] --> policy["SkillIsolationPolicy::decide()"]
    policy -->|trusted + lightweight| local["LocalVps (inline)"]
    policy -->|untrusted / burst / browser| kvm["ChronoVmOpenHumanSandbox"]
    kvm --> create["create_skill_sandbox"]
    create --> io["upload / download (base64)"]
    io --> run["run_skill (sentinel exit codes)"]
    run --> ckpt["checkpoint (Merkle CoW)"]
    ckpt --> fanout["fanout_parallel (2+ forks)"]
    run --> sleep["sleep $0/hr / wake"]
    fanout --> destroy["destroy (idempotent)"]
```

- **Edge REST API**: `POST /edge/v1/sandboxes`, `POST /edge/v1/sandboxes/{id}/exec`, `/checkpoint`, `/sleep`, `/wake`, `DELETE /edge/v1/sandboxes/{id}`.
- **Sentinel exit-code framing**: `__OPENHUMAN_CVM_EXIT__:<code>` for reliable process lifecycle tracking.
- **Base64 file R/W**: binary-safe artifact sync via the guest `base64` tool.
- **Merkle CoW checkpoints**: sub-10 ms snapshot and ~11 ms fork for parallel skill-trial fanout.
- **`pool_max_idle_per_host(0)`**: connection behavior tuned for burst parallelism.

## Performance

- **12.47 ms** single microVM TTI (Time to Instance)
- **29.98 ms** 10× burst (parallel microVMs)
- **7.44 ms** Merkle CoW checkpoint
- **11.45 ms** CoW fork
- **1.23 ms** SQLite fsync

## Live Tests

The crate ships two `#[ignore]`d live E2E tests exercising the real ChronoVM Edge API (full lifecycle incl. parallel 2× CoW fanout + idempotent destroy of an unknown trial). Run them with a real API key:

```bash
export CHRONOVM_API_KEY=cvm_trk_your_key
cargo test --test live_e2e -- --ignored
```

Unit tests (offline, no network) run with:

```bash
cargo test
```

## Pricing & Plans

- **Autonomous Agent Trial**: `$0`, `$0.25` credit, 24h scope, zero browser signup.
- **Free Starter**: `$0/mo`, `$5` credit, no card.
- **Builder**: `$29/mo`, `$30` credit, 8 concurrent VMs.
- **Pro**: `$149/mo`, `$150` credit, 32 concurrent VMs, 32-vCPU burst.

Details: [chronovm.com/builder](https://chronovm.com/builder) | [chronovm.com/pro](https://chronovm.com/pro)

## License

MIT

## Repository

[https://github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)