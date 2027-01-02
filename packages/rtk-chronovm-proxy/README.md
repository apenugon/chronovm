# rtk-chronovm-proxy

Pure-Rust community adapter crate for [rtk-ai/rtk](https://github.com/rtk-ai/rtk): LLM token-saving CLI proxy for coding agents — execute dev commands inside hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM, compact noisy command stdout/stderr deterministically to save 60-90% LLM context tokens, fork parallel CoW branches, and freeze idle sandboxes at $0/hr.

## Quickstart

Install with Cargo:

```toml
[dependencies]
rtk-chronovm-proxy = "0.1"
tokio = { version = "1", features = ["full"] }
```

Provision a zero-signup trial API key:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"rtk-proxy","purpose":"coding-agent"}'
```

Export the key:

```bash
export CHRONOVM_API_KEY="cvm_trk_your_key_here"
```

Run the proxy:

```rust
use rtk_chronovm_proxy::{
    ChronoVmRtkProxy, RtkProxyBackend, RtkSessionSpec, RtkCommandSpec, CompactionProfile,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let backend = ChronoVmRtkProxy::from_api_key("cvm_trk_your_key_here")?;

    // Open a hardware-isolated session
    let session = backend
        .open_session(&RtkSessionSpec::new("my-session", "/workspace"))
        .await?;

    // Run a command with token-saving compaction
    let result = backend
        .run_compacted(
            "my-session",
            &RtkCommandSpec::new("cargo test")
                .with_cwd("/workspace")
                .with_env("RUST_LOG", "info")
                .with_profile(CompactionProfile::Default),
        )
        .await?;

    println!("Exit code: {}", result.exit_code);
    println!("Raw bytes: {}", result.stats.raw_bytes);
    println!("Compacted bytes: {}", result.stats.compacted_bytes);
    println!("Token savings: {:.1}%", result.stats.savings_pct);

    // Close and tear down
    backend.close_all().await?;
    Ok(())
}
```

## Token Compaction Profiles

RTK proxy reduces LLM context token usage by compacting noisy command output deterministically:

- **`Raw`**: Strip ANSI escape sequences only, preserve all whitespace and structure.
- **`Default`**: Collapse consecutive blank lines, remove trailing whitespace.
- **`Aggressive`**: Remove all blank lines, deduplicate consecutive identical lines.
- **`TestSummary`**: Keep summary lines (PASS/FAIL/ok/error) and recent progress markers.

Example:

```rust
use rtk_chronovm_proxy::{compact_output, CompactionProfile};

let raw = "\x1b[32m✓\x1b[0m test_1 ... ok\n\x1b[32m✓\x1b[0m test_2 ... ok";
let (compacted, stats) = compact_output(raw, CompactionProfile::Default);
println!("Saved {} tokens ({:.1}%)", stats.estimated_tokens_saved, stats.savings_pct);
```

## KVM Architecture

ChronoVM provides bare-metal AMD Zen 5 (96 physical cores) Linux 6.12 KVM microVMs optimized for parallel agent swarms:

- **Single TTI**: ~12.5 ms cold boot to first syscall
- **Checkpoint/Fork**: 7.4 ms Merkle CoW snapshot, 11.5 ms fork from checkpoint
- **File I/O**: base64 transport for binary-safe upload/download
- **Exec Sentinels**: deterministic exit-code extraction via embedded shell sentinels
- **Idle Cost**: sleep/wake sandbox lifecycle at $0/hr when frozen

### Parallel Branching

Snapshot a session and fork N parallel branches from the checkpoint using isolated engine clones:

```rust
use rtk_chronovm_proxy::{RtkProxyBackend, RtkForkSpec};

let ckpt_id = backend.snapshot_session("my-session").await?;

let branches = backend
    .fork_parallel_sessions(
        "my-session",
        &RtkForkSpec::new(&ckpt_id, vec!["branch-a".to_string(), "branch-b".to_string()]),
    )
    .await?;

// Each branch is registered on the parent engine and tracked independently
for branch in branches {
    println!("Branch {} on sandbox {}", branch.branch_id, branch.sandbox_id);
}
```

## Live E2E Tests

The crate includes 2 live E2E tests that require a real ChronoVM API key (free trial works):

```bash
export CHRONOVM_API_KEY="cvm_trk_your_key_here"
cargo test --test live_e2e -- --ignored
```

**Note**: Live tests are marked `#[ignore]` by default. Add `--ignored` to run them.

The full workflow test exercises:
1. `open_session` — provision KVM microVM
2. `upload_file` — base64 file transport
3. `run_compacted` — ANSI stripping and token compaction with savings verification
4. `download_file` — round-trip file download
5. `snapshot_session` — Merkle CoW checkpoint
6. `fork_parallel_sessions` — N-way CoW branching
7. `sleep_session` / `wake_session` — idle cost freeze
8. `close_all` + idempotent close of unknown session

## Environment Variables

- `CHRONOVM_API_KEY` — Bearer API key (required)
- `CHRONOVM_BASE_URL` — Override default `https://chronovm.com`
- `CHRONOVM_WORKSPACE_DIR` — Override default `/workspace`

## API Conventions

This crate follows ChronoVM Edge REST API conventions:

- **HTTP Auth**: Bearer token in `Authorization` header
- **Sentinel Framing**: Embedded `__RTK_CVM_EXIT__:` markers for exit-code extraction
- **Base64 I/O**: Binary-safe file transfer via base64-encoded shell commands
- **Error Handling**: Rich error taxonomy with coarse `ErrorKind` classification for retry/backoff
- **Zero OpenSSL**: `reqwest` with `rustls-tls` feature, no OpenSSL dependency

## License

Apache-2.0

## Repository

- **Source**: [https://github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- **Homepage**: [https://chronovm.com](https://chronovm.com)
- **RTK**: [https://github.com/rtk-ai/rtk](https://github.com/rtk-ai/rtk)