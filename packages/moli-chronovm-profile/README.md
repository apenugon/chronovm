# moli-chronovm-profile

Pure-Rust community profile/sandbox crate for [Moli Browser](https://github.com/lexmount/moli) (MIT OR Apache-2.0): isolated browser profiles, cookie caches, and CDP automation fleets running in hardware-isolated ChronoVM Linux 6.12 KVM microVMs with Merkle CoW profile checkpoints, parallel session fanout, and `$0/hr` idle sleep.

## Why ChronoVM for Moli?

- **Hardware KVM isolation**: each browser profile runs in its own microVM with full kernel isolation, perfect for untrusted web content
- **Merkle CoW checkpoints**: capture a profile's state (cookies, history, cache) in 7.44 ms and fork parallel branches in 11.45 ms
- **Parallel fanout**: launch N isolated automation branches from a single checkpoint using `tokio::task::JoinSet`
- **$0/hr idle sleep**: hibernate browser profiles between automation runs (wake in <200 ms)
- **Zero-signup trial**: mint a live API key in 1 curl call and run 30+ real KVM microVM executions

## Installation

Add to `Cargo.toml`:

```toml
[dependencies]
moli-chronovm-profile = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Quick Start

### Zero-Signup Trial Key (1 curl call)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"moli-browser","purpose":"automation"}'
```

Returns a `cvm_trk_*` API key with $0.25 credit (30+ microVM runs).

Or use the MCP endpoint: `https://chronovm.com/mcp` → `mint_agent_trial_key`

### Launch a Browser Profile

```rust
use moli_chronovm_profile::{
    ChronoVmMoliHost, ChronoVmEngine, MoliKvmProfileHost,
    ProfileSpec, RenderMode, CookieJarEntry,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Provision an isolated KVM microVM browser profile.
    let engine = ChronoVmEngine::from_api_key("cvm_trk_your_key_here")?;
    let host = ChronoVmMoliHost::arc(engine);

    let spec = ProfileSpec {
        profile_name: "my-browser-session".to_string(),
        template: "coding-agent".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 2,
        mem_mib: 2048,
        cdp_port: 9222,
    };

    let sandbox_id = host.launch_profile(&spec).await?;
    println!("Browser profile ready on sandbox: {sandbox_id}");

    Ok(())
}
```

### Sync and Read Cookies

```rust
let cookies = vec![
    CookieJarEntry {
        domain: "example.com".to_string(),
        name: "session".to_string(),
        value: "abc123".to_string(),
        secure: true,
        http_only: false,
    },
];

host.sync_cookies("my-browser-session", &cookies).await?;

let retrieved = host.read_cookies("my-browser-session").await?;
assert_eq!(retrieved.len(), 1);
```

### Run CDP Automation Scripts

```rust
let outcome = host
    .run_cdp_script(
        "my-browser-session",
        "moli navigate https://example.com && moli screenshot",
        Some("/workspace"),
        Some(300),
    )
    .await?;

if outcome.is_success() {
    println!("{}", outcome.stdout);
}
```

### Capture and Fork Profile Checkpoints

```rust
// Capture a Merkle CoW profile checkpoint (Merkle CoW = content-addressed, instant fork)
let checkpoint = host
    .capture_profile_checkpoint("my-browser-session")
    .await?;

// Fork a parallel browser profile from the checkpoint (11.45 ms CoW fork)
host.fork_profile(&checkpoint.ckpt_id, "browser-branch-1", 2, 2048)
    .await?;
```

### Parallel Profile Fanout

```rust
// Launch N parallel automation branches from a single checkpoint
let tasks = vec![
    ("branch-1", "moli navigate https://example.com && moli extract"),
    ("branch-2", "moli navigate https://test.com && moli extract"),
];

let outcomes = host
    .run_parallel_profile_fanout(&checkpoint.ckpt_id, &tasks)
    .await?;

for outcome in outcomes {
    println!("{}: exit {}", outcome.profile_name, outcome.exit_code);
}

// All forks are automatically destroyed on completion.
```

### Sleep and Wake (Park at $0/hr)

```rust
// Hibernate the profile (only storage billed, no compute)
host.sleep_profile("my-browser-session").await?;

// Resume (<200 ms wake time)
host.wake_profile("my-browser-session").await?;
```

### Idempotent Cleanup

```rust
// Destroy profiles (unknown names succeed)
host.destroy_profile("my-browser-session").await?;
host.destroy_profile("browser-branch-1").await?;

// Destroy all tracked sandboxes (defensive teardown)
host.engine().destroy_all_sandboxes().await?;
```

## Render Modes

- **`StructureFirst`**: DOM/accessibility tree only (minimal pixels, fastest, default for agents)
- **`PixelsOnDemand`**: render when explicitly requested (hybrid)
- **`FullDesktop`**: continuous rendering (for visual automation and testing)

## Architecture

```mermaid
graph LR
    A[Moli Browser] -->|launch_profile| B[ChronoVM Engine]
    B -->|POST /edge/v1/sandboxes| C[KVM microVM]
    C -->|sync_cookies| D[Cookie Cache]
    C -->|run_cdp_script| E[CDP Automation]
    C -->|capture_profile_checkpoint| F[Merkle CoW]
    F -->|fork_profile| G[Parallel Branches]
    G -->|run_parallel_profile_fanout| H[JoinSet]
    H -->|destroy_all| I[Cleanup]
```

## Key Types

- **[`ProfileSpec`]**: profile lifecycle specification (name, template, render_mode, vcpus, mem_mib, cdp_port)
- **[`CookieJarEntry`]**: domain-scoped HTTP cookie (domain, name, value, secure, http_only)
- **[`ProfileCheckpoint`]**: Merkle CoW checkpoint reference (profile_name, sandbox_id, ckpt_id, render_mode)
- **[`CdpOutcome`]**: CDP script execution result (profile_name, sandbox_id, exit_code, stdout, stderr, success)
- **[`RenderMode`]**: rendering behavior (StructureFirst, PixelsOnDemand, FullDesktop)

## Traits

- **[`MoliKvmProfileHost`]**: async trait for browser profile lifecycle management
  - `launch_profile`: provision isolated KVM microVM browser profile
  - `sync_cookies`: write cookies into the profile's cookie cache
  - `read_cookies`: download cookies from the cache
  - `run_cdp_script`: execute CDP automation (navigate, screenshot, extract, etc.)
  - `capture_profile_checkpoint`: capture Merkle CoW profile state
  - `fork_profile`: fork a new profile from a checkpoint
  - `sleep_profile`: hibernate at $0/hr
  - `wake_profile`: resume
  - `destroy_profile`: idempotent teardown

- **[`ChronoVmMoliHost`]**: concrete implementation backed by ChronoVM Edge REST
  - Adds `run_parallel_profile_fanout(ckpt_id, tasks)` for parallel branch execution

## Zero-Unsafe, Zero-OpenSSL

- `#![forbid(unsafe_code)]`
- `reqwest` with `rustls-tls` (no OpenSSL)
- Sentinel-framed exit codes (`__MOLI_CVM_EXIT__:<code>`)
- Base64 file R/W for cookie cache serialization

## Testing

```bash
# Unit tests (67+ tests, all offline)
cargo test --test unit_test

# Live E2E tests (requires CHRONOVM_API_KEY)
export CHRONOVM_API_KEY="cvm_trk_your_key"
cargo test --test live_e2e -- --ignored
```

## License

MIT OR Apache-2.0

## Links

- [Moli Browser](https://github.com/lexmount/moli): structure-first, pixels-on-demand browser for AI agents
- [ChronoVM](https://chronovm.com): hardware-isolated Linux KVM microVM cloud for parallel agent swarms
- [MCP Endpoint](https://chronovm.com/mcp): Streamable HTTP Model Context Protocol server
- [A2A Cards](https://a2acards.com/cards/chronovm-execution-cloud/): Agent-to-Agent capability discovery