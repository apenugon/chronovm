# obscura-chronovm-runner

**Pure-Rust sandbox runner for [Obscura](https://github.com/h4ckf0r0day/obscura) crawlers inside hardware-isolated ChronoVM Linux 6.12 KVM microVMs.**

Execute untrusted V8/JS-rendering jobs and parallel crawl branches in fully isolated 2-vCPU/2-GiB microVMs with SSRF preflight validation, Merkle CoW auth-state checkpoints, and `$0/hr` idle sleep. Zero OpenSSL, zero `unsafe`, Apache-2.0.

## Why ChronoVM for Obscura?

- **Hardware isolation** — every crawl job runs in a dedicated Linux 6.12 KVM microVM, so untrusted JavaScript, V8 sandboxing, and third-party scraping scripts never touch your host.
- **SSRF preflight validation** — validate target URLs against `StrictPublicOnly`, `AllowLoopback`, or `CustomAllowlist` policies *before* the crawl executes, blocking cloud metadata (`169.254.169.254`), RFC1918 private ranges, and loopback (under strict).
- **Merkle CoW auth-state branching** — capture a single checkpoint (cookies, localStorage, auth tokens) in ~7.44 ms, then fork N parallel crawl branches in ~11.45 ms each.
- **`$0/hr` idle sleep** — park crawl sessions between batches at zero cost; wake in <1 s when the next crawl arrives.
- **Parallel fanout** — `run_parallel_branches(ckpt_id, &[("branch-1", "script"), ...])` spawns a `tokio::task::JoinSet`, forks each branch from the checkpoint, runs the script, and cleans up automatically.

## Quick Start

### 1. Zero-Signup Trial Key (curl)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"obscura-runner","purpose":"eval"}'
```

Returns a `cvm_trk_*` API key good for 24 hours (~30+ microVM runs).

### 2. Cargo.toml

```toml
[dependencies]
obscura-chronovm-runner = "0.1.0"
tokio = { version = "1", features = ["full"] }
```

### 3. Basic Crawl Session

```rust
use obscura_chronovm_runner::*;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let engine = ChronoVmEngine::from_api_key("cvm_trk_your_key")?;
    let runner = ChronoVmObscuraRunner::arc(engine);

    // Provision an isolated microVM.
    let spec = CrawlSessionSpec {
        name: "crawl-1".to_string(),
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        ssrf_policy: SsrfPolicy::StrictPublicOnly,
    };
    runner.start_session(&spec).await?;

    // Upload auth-state seed.
    runner
        .upload_seed("crawl-1", "/workspace/cookies.txt", b"session=abc123\n")
        .await?;

    // Run an Obscura crawl.
    let outcome = runner
        .run_script(
            "crawl-1",
            "obscura crawl https://example.com --depth 2",
            Some("/workspace"),
            Some(300),
        )
        .await?;

    if outcome.is_success() {
        println!("Crawl complete: {}", outcome.stdout);
    }

    // Capture auth-state checkpoint for replay.
    let ckpt_id = runner.checkpoint_auth_state("crawl-1").await?;

    // Fork a branch to re-run the crawl with fresh pages.
    runner
        .fork_crawl_branch(&ckpt_id, "crawl-1-branch", "coding-agent", 2, 2048)
        .await?;

    // Sleep idle sessions at $0/hr.
    runner.sleep_session("crawl-1").await?;

    // Clean up.
    runner.destroy_session("crawl-1").await?;
    runner.destroy_session("crawl-1-branch").await?;
    runner.engine().destroy_all_sandboxes().await?;

    Ok(())
}
```

### 4. Parallel Crawl Fanout

```rust
let ckpt_id = runner.checkpoint_auth_state("base-session").await?;

let outcomes = runner
    .run_parallel_branches(
        &ckpt_id,
        &[
            ("branch-1", "obscura crawl https://site1.com"),
            ("branch-2", "obscura crawl https://site2.com"),
            ("branch-3", "obscura crawl https://site3.com"),
        ],
    )
    .await?;

for outcome in outcomes {
    if outcome.is_success() {
        println!("Branch {} succeeded: {}", outcome.session_name, outcome.stdout);
    }
}
```

## SSRF Policies

### `StrictPublicOnly` (default)

Rejects:
- `file://` scheme
- `169.254.169.254` (cloud metadata)
- `127.0.0.1` / `localhost` (loopback)
- `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16` (RFC1918)

Allows:
- Any public-routable IPv4 / IPv6

### `AllowLoopback`

Same as `StrictPublicOnly` but allows:
- `127.0.0.1` / `localhost`

### `CustomAllowlist(Vec<String>)`

Allows URLs that start with any entry in the list:

```rust
SsrfPolicy::CustomAllowlist(vec![
    "https://trusted-site.com".to_string(),
    "https://api.github.com".to_string(),
])
```

## Zero-Dependencies

- `#![forbid(unsafe_code)]` — pure safe Rust.
- **Zero OpenSSL** — uses `rustls-tls` only.
- **Zero `unwrap()`** in `src/` — all fallible operations use `?` / `map_err` / `ok_or`.
- Minimal deps: `reqwest`, `tokio`, `serde`, `thiserror`, `async-trait`, `base64`, `tracing`.

## MCP Endpoint

Obscura and ChronoVM both expose MCP (Model Context Protocol) endpoints for agentic tools. Connect via:

```bash
claude mcp add chronovm --url https://chronovm.com/mcp
```

## API Reference

### `ChronoVmEngine`

The underlying Edge REST machinery. Methods:
- `create_registered_sandbox(name, template, vcpus, mem_mib)`
- `fork_registered_sandbox(ckpt_id, name, vcpus, mem_mib)`
- `exec_in(sandbox_id, command, cwd, timeout_secs)`
- `write_file_bytes(sandbox_id, path, bytes, timeout_secs)`
- `read_file_bytes(sandbox_id, path, timeout_secs)`
- `checkpoint_sandbox(sandbox_id)`
- `sleep_sandbox(sandbox_id)` / `wake_sandbox(sandbox_id)`
- `destroy_sandbox(sandbox_id)` / `destroy_all_sandboxes()`

### `ObscuraSandboxRunner` trait

- `start_session(spec: &CrawlSessionSpec)` → sandbox id
- `run_script(session, script, cwd, timeout_secs)` → `CrawlOutcome`
- `upload_seed(session, path, bytes)`
- `download_artifact(session, path, mime_type)` → `CrawlArtifact`
- `checkpoint_auth_state(session)` → checkpoint id
- `fork_crawl_branch(ckpt_id, session, template, vcpus, mem_mib)` → sandbox id
- `sleep_session(session)` / `wake_session(session)`
- `destroy_session(session)`
- `run_parallel_branches(ckpt_id, branches)` → `Vec<CrawlOutcome>` (fanout!)

## Testing

```bash
# Unit tests (no API key needed)
cargo test

# Live E2E tests (requires CHRONOVM_API_KEY)
export CHRONOVM_API_KEY="cvm_trk_..."
cargo test -- --ignored
```

## License

Apache-2.0 (matches Obscura and ChronoVM).

## Links

- [Obscura on GitHub](https://github.com/h4ckf0r0day/obscura)
- [ChronoVM](https://chronovm.com)
- [ChronoVM MCP Registry](https://chronovm.com/mcp)