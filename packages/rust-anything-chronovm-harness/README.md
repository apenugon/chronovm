# rust-anything-chronovm-harness

Pure-Rust community differential-testing harness for [Rust Anything](https://github.com/erkamyaman/rust-anything) (MIT):

> **"Check a Rust port against the program it replaces."**

The harness runs original-program recordings and Rust-port replays side-by-side inside **identical forked ChronoVM Linux 6.12 KVM microVMs** (Merkle CoW checkpoints + `tokio::task::JoinSet`) and computes **exact byte-for-byte parity diffs**.

## How it works

```mermaid
flowchart LR
    base["Base microVM\n(original program + fixtures)"] -->|"POST /checkpoint\nMerkle CoW"| ckpt["Checkpoint id"]
    ckpt -->|"fork 1"| orig["original branch VM"]
    ckpt -->|"fork 2"| port["rust_port branch VM"]
    orig -->|"exec original_cmd"| cmp["compare_runs\nexit code, stdout, stderr"]
    port -->|"exec rust_port_cmd"| cmp
    cmp --> report["DifferentialReport\nExactMatch / Mismatch"]
    orig -->|"DELETE"| gone["destroyed"]
    port -->|"DELETE"| gone
```

1. **`prepare_base`** — provision one base KVM microVM from the `coding-agent` template.
2. **`upload_fixture` / `download_fixture`** — move fixtures in/out via base64 file R/W.
3. **`snapshot_base`** — capture one Merkle CoW checkpoint (~7 ms).
4. **`run_differential_pair`** — fork **two identical branch VMs** from that checkpoint concurrently (`tokio::task::JoinSet`), run `original_cmd` and `rust_port_cmd` in parallel, compare exit code → stdout → stderr byte-for-byte, then destroy both branch VMs.
5. **`sleep_base` / `wake_base`** — park the base at **`$0/hr`** between porting iterations and resume it in milliseconds.
6. **`destroy_base`** — idempotent teardown (404-tolerant).

## Quick start

Zero-signup trial key (no browser, no credit card):

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"rust-anything","purpose":"differential-testing"}'
```

Or connect the Streamable HTTP MCP endpoint `https://chronovm.com/mcp` and call the zero-auth tool `mint_agent_trial_key`.

```rust,no_run
use rust_anything_chronovm_harness::*;

# async fn run() -> Result<(), Error> {
let harness = ChronoVmRustAnythingHarness::from_api_key("cvm_trk_...")?;

harness.prepare_base("rust-anything-base").await?;
harness.upload_fixture("rust-anything-base", "/workspace/input.txt", b"42\n").await?;
let ckpt = harness.snapshot_base("rust-anything-base").await?;

// One fork per branch; both run concurrently and are destroyed on completion.
let report = harness
    .run_differential_pair(
        &ckpt,
        "case-1",
        "./original_program /workspace/input.txt",
        "./rust_port /workspace/input.txt",
    )
    .await?;

if report.is_match() {
    println!("byte-for-byte parity for {}", report.case_id);
} else {
    println!("{:?}", report.verdict); // ExitCodeMismatch / StdoutMismatch / StderrMismatch
}

// $0/hr between iterations; wake is ~ms.
harness.sleep_base("rust-anything-base").await?;
harness.wake_base("rust-anything-base").await?;
harness.destroy_base("rust-anything-base").await?;
# Ok(())
# }
```

## Verdicts

| Verdict | Meaning |
| --- | --- |
| `ExactMatch` | exit code, stdout, and stderr identical |
| `ExitCodeMismatch { original, port }` | different exit status |
| `StdoutMismatch { original, port }` | same exit code, different stdout bytes |
| `StderrMismatch { original, port }` | same exit code + stdout, different stderr bytes |

## Configuration

| Env var | Default | Purpose |
| --- | --- | --- |
| `CHRONOVM_API_KEY` | — | Bearer key (`cvm_trk_*` trial works) |
| `CHRONOVM_BASE_URL` | `https://chronovm.com` | Edge REST base URL |
| `CHRONOVM_WORKSPACE_DIR` | `/workspace` | Guest workspace path |

Template is always `"coding-agent"`; vCPU/memory default to 2/2048 and are overridable via `ChronoVmConfig`.

## Tests

```bash
cargo test              # 60+ unit + doc tests (offline)
cargo test -- --ignored # live e2e against ChronoVM (needs CHRONOVM_API_KEY)
```

## Dependencies

Pure Rust only: `reqwest` with `rustls-tls` (zero OpenSSL), `tokio`, `async-trait`, `serde`, `thiserror`, `base64`, `tracing`. `#![forbid(unsafe_code)]`, zero `unwrap()` in `src/`.