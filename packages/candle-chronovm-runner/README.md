# candle-chronovm-runner

**Pure-Rust community adapter crate for [huggingface/candle](https://github.com/huggingface/candle)** (minimalist ML framework for Rust): cache model weights/tokenizers once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm model workspace once via Merkle CoW, fan out parallel CPU/AVX-512 inference & eval shards up to 32 vCPU via CoW forks, and freeze warm model VMs at `$0/hr` between eval batches.

## Overview

Warming Candle model caches locally is slow and per-run — every eval batch re-downloads weights, re-compiles kernels, and re-loads the tokenizer. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted model weights, tokenizer configs, and eval prompts never touch your host.
- **Cache once, fork many**: warm the model workspace (weights download + tokenizer cache + `candle-infer` install) in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel inference/eval shard branches in ~11 ms each (up to 32 vCPU Pro burst on Zen 5 with AVX-512).
- **`$0/hr` freezing**: idle model VMs sleep at zero cost between eval batches and wake in milliseconds.
- **`CandleKvmRunner` trait / `ChronoVmCandleRunner`**: `provision_workspace`, `sync_manifest`, `read_workspace_file`, `run_job` (POSIX `export` env + cwd + `candle-infer` rendering), `snapshot_model_workspace`, `fanout_eval_cow` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__CANDLE_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"candle-runner","purpose":"inference"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
candle-chronovm-runner = { git = "https://github.com/apenugon/chronovm", package = "candle-chronovm-runner" }
tokio = { version = "1", features = ["full"] }
```

### Run Candle Inference & Eval Shards in a Warm Model Workspace MicroVM

```rust,no_run
use candle_chronovm_runner::{
    CandleDtype, CandleJobSpec, CandleKvmRunner, CandleWorkspaceSpec, ChronoVmCandleRunner,
};

# async fn example() -> Result<(), candle_chronovm_runner::Error> {
let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_demo_key")?;

// Provision a warm model workspace microVM (template defaults to "coding-agent").
let ws = runner
    .provision_workspace(
        &CandleWorkspaceSpec::new("candle-dev-1", "/workspace")
            .with_env("HF_HUB_OFFLINE", "0"),
    )
    .await?;

// Sync the model manifest (weights/tokenizer cache list) into the microVM.
runner
    .sync_manifest(
        "candle-dev-1",
        r#"{"models":[{"id":"hf-internal-testing/tiny-random-gpt2"}]}"#,
    )
    .await?;

// Run a real inference job (rendered as
// `'/usr/local/bin/candle-infer' --model '...' --prompt '...' --dtype 'F16' --max-tokens 32 --seed 7`).
let outcome = runner
    .run_job(
        "candle-dev-1",
        &CandleJobSpec::new(
            "infer-0",
            "/usr/local/bin/candle-infer",
            "hf-internal-testing/tiny-random-gpt2",
            "The capital of France is",
        )
        .with_dtype(CandleDtype::F16)
        .with_seed(7)
        .with_timeout(300),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm model workspace (Merkle CoW checkpoint).
let snap = runner.snapshot_model_workspace("candle-dev-1", "after-cache").await?;

// Fan out parallel CoW branches — up to 32 concurrent eval shards.
let report = runner
    .fanout_eval_cow(
        "candle-dev-1",
        &snap,
        &[
            CandleJobSpec::new(
                "eval-gsm8k",
                "/usr/local/bin/candle-infer",
                "hf-internal-testing/tiny-random-gpt2",
                "Question: 2 + 2?",
            )
            .with_dtype(CandleDtype::Q8_0),
            CandleJobSpec::new(
                "eval-hellaswag",
                "/usr/local/bin/candle-infer",
                "hf-internal-testing/tiny-random-gpt2",
                "The team scored a goal when",
            ),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze idle at $0/hr; wake on demand.
runner.freeze_workspace("candle-dev-1").await?;
runner.wake_workspace("candle-dev-1").await?;

// Tear everything down idempotently.
runner.destroy_all().await?;
# Ok(())
# }
```

## Domain Model

| Type | Purpose |
| --- | --- |
| `CandleDtype` | `F32` / `F16` / `Bf16` / `Q4K` / `Q8_0` tensor & quantization dtype selection + `bytes_per_element()` / `estimated_weight_mib()` / `is_quantized()` |
| `CandleEnvReason` | `ParallelCoWFanout` / `NativeAvx512Required` / `WeightCacheReuse` / `IdleCostFreeze` / `ExplicitPolicyOverride` |
| `CandleWorkspaceSpec` | `workspace_id`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` + `model_cache_dir()` / `manifest_path()` / builder / validation |
| `CandleJobSpec` | `job_id`, `binary_path`, `model_id`, `prompt`, `dtype`, `max_tokens`, `temperature`, `seed`, `extra_args`, `cwd`, `env`, `timeout_secs` |
| `build_candle_command(&CandleJobSpec)` | renders `candle-infer --model ... --prompt ... --dtype ... --max-tokens ... [--temperature] [--seed] [extras]` with safe POSIX quoting |
| `CandleJobOutcome` | `job_id`, `model_id`, `workspace_id`, `sandbox_id`, `exit_code`, `stdout`, `stderr`, `duration_ms` + `is_success()` / `trimmed_stdout()` |
| `CandleEvalReport` | `checkpoint_id`, `outcomes`, `passed`, `failed` + `retally()` / `all_passed()` / `mean_success_duration_ms()` |
| `CandleWorkspaceSnapshot` | `workspace_id`, `checkpoint_id`, `cache_key` for CoW dedup |
| `CandleWorkspace` | live workspace handle with `is_ready()` / `env_pairs()` |
| `derive_cache_key(files)` | deterministic FNV-1a content key for warm-snapshot reuse |

## Parallel fanout & registration contract

`fanout_eval_cow` forks each eval shard from the Merkle CoW checkpoint using
`ChronoVmEngine::clone_for_parallel()` (isolated registry per branch). Every
forked sandbox is then registered in **both**:

1. the parent `self.state.engine` registry (`register_sandbox`) — so subsequent
   `exec` / `read` / `destroy` calls that resolve logical names hit the right VM; and
2. the parent domain tracker map (`track_workspace`) — so `get_workspace`,
   `freeze_workspace`, and `destroy_all` see every branch.

This is why `destroy_all` after a fanout tears down the parent **and** every
branch cleanly, and why an idempotent `destroy_workspace("never-existed")`
still succeeds (404 is treated as success).

## Tests

```bash
# 130 offline unit tests (no network required)
cargo test --test unit_test

# 8 in-crate unit tests
cargo test --lib

# 1 no_run doc test
cargo test --doc

# 2 live end-to-end tests against a real ChronoVM microVM
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/candle-infer` executable shim
inside the `coding-agent` template before exercising `run_job` and
`fanout_eval_cow`, verifying exit 0, `.trim()`-checked stdout, freeze/wake,
`destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0