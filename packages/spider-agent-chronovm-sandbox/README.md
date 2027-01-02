# spider-agent-chronovm-sandbox

Pure-Rust community adapter crate for [spider-rs/spider]'s `spider_agent` concurrent web-automation/research agents, providing hardware-isolated Linux 6.12 KVM microVMs via ChronoVM bare-metal AMD Zen 5 servers with **Merkle CoW crawl-session forks** and **$0/hr sleep/wake**.

## Overview

This crate gives concurrent `spider_agent` instances isolated Linux microVMs for:
- **Web crawlers**: Concurrent URL extraction with auth-state branching
- **Research agents**: Hardware-isolated data processing per agent
- **Browser automation**: `desktop-agent` template with Chromium/VNC support
- **Coding agents**: `coding-agent` template for code generation & testing

All sandboxes run on **bare-metal AMD EPYC 9R45 Turin (Zen 5)** with **Linux 6.12 KVM**, enabling:
- **~7.44 ms** Merkle CoW checkpoint (snapshot filesystem & memory)
- **~11.45 ms** CoW fork (new VM from checkpoint, no copy)
- **$0/hr** sleep for idle sandboxes (preserves state)

## Installation

Add to `Cargo.toml`:

```toml
[dependencies]
spider-agent-chronovm-sandbox = "0.1.0"
tokio = { version = "1", features = ["full"] }
```

## Quick Start

### Zero-Signup Trial Key (30+ real KVM runs)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"spider-agent","purpose":"crawl"}'
```

Returns a 24h `cvm_trk_*` key with $0.25 credit.

Or use the MCP endpoint `mint_agent_trial_key` (no API key needed).

### Basic Usage

```rust
use spider_agent_chronovm_sandbox::*;
use serde_json::json;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build engine from environment (CHRONOVM_API_KEY)
    let engine = ChronoVmEngine::from_env()?;
    let registry = SpiderChronoVmRegistry::new(Arc::new(engine)).await?;

    // Create a sandbox for a web crawler
    let result = registry.dispatch(
        "chronovm_create_sandbox",
        json!({
            "name": "crawler-1",
            "template": "coding-agent",
            "vcpus": 2,
            "mem_mib": 2048
        })
    ).await?;

    println!("Created sandbox: {}", result.body["sandbox_id"]);

    // Write a seed URL
    let seed = b"https://example.com\n";
    let seed_b64 = encode_base64(seed);
    registry.dispatch(
        "chronovm_write_file",
        json!({
            "sandbox_id": "crawler-1",
            "path": "/workspace/seeds.txt",
            "content_b64": seed_b64
        })
    ).await?;

    // Crawl the URL
    let result = registry.dispatch(
        "chronovm_exec",
        json!({
            "sandbox_id": "crawler-1",
            "command": "cat /workspace/seeds.txt | head -1 | xargs -I{} curl -s {}",
            "cwd": "/workspace"
        })
    ).await?;

    if result.success {
        println!("Crawl output: {}", result.body["stdout"]);
    }

    // Checkpoint the auth state
    let result = registry.dispatch(
        "chronovm_checkpoint",
        json!({
            "sandbox_id": "crawler-1"
        })
    ).await?;

    let ckpt_id = result.body["ckpt_id"].as_str().unwrap();

    // Fork for parallel crawling
    let result = registry.dispatch(
        "chronovm_fork",
        json!({
            "ckpt_id": ckpt_id,
            "name": "crawler-2"
        })
    ).await?;

    println!("Forked sandbox: {}", result.body["sandbox_id"]);

    // Clean up all sandboxes
    registry.destroy_all_sandboxes().await?;

    Ok(())
}
```

## Nine Tools

1. **chronovm_create_sandbox** — Provision a new microVM
2. **chronovm_exec** — Run shell command (with cwd & timeout)
3. **chronovm_write_file** — Write file (base64 round-trip)
4. **chronovm_read_file** — Read file (base64 round-trip)
5. **chronovm_checkpoint** — Merkle CoW snapshot (~7.44 ms)
6. **chronovm_fork** — New VM from checkpoint (~11.45 ms)
7. **chronovm_sleep** — Hibernate at $0/hr
8. **chronovm_wake** — Resume hibernated VM
9. **chronovm_destroy** — Destroy VM (idempotent 404)

## Parallel Crawl Fanout

Fork N concurrent branches from one checkpoint for web crawlers:

```rust
use spider_agent_chronovm_sandbox::*;
use std::sync::Arc;

async fn parallel_crawl() -> Result<(), Box<dyn std::error::Error>> {
    let engine = ChronoVmEngine::from_env()?;
    let registry = SpiderChronoVmRegistry::new(Arc::new(engine)).await?;

    // Create base sandbox with auth state
    registry.dispatch(
        "chronovm_create_sandbox",
        json!({"name": "base", "template": "coding-agent"})
    ).await?;

    // Write auth state (cookies, tokens)
    let auth = b"cookie=value\n";
    let auth_b64 = encode_base64(auth);
    registry.dispatch(
        "chronovm_write_file",
        json!({
            "sandbox_id": "base",
            "path": "/workspace/.auth",
            "content_b64": auth_b64
        })
    ).await?;

    // Checkpoint base
    let result = registry.dispatch(
        "chronovm_checkpoint",
        json!({"sandbox_id": "base"})
    ).await?;

    let ckpt_id = result.body["ckpt_id"].as_str().unwrap();

    // Parallel fanout: 5 concurrent crawler branches
    let branches = vec![
        ("crawler-1", "curl https://site1.com > /workspace/out1.html"),
        ("crawler-2", "curl https://site2.com > /workspace/out2.html"),
        ("crawler-3", "curl https://site3.com > /workspace/out3.html"),
        ("crawler-4", "curl https://site4.com > /workspace/out4.html"),
        ("crawler-5", "curl https://site5.com > /workspace/out5.html"),
    ];

    let results = registry
        .run_parallel_crawl_fanout(ckpt_id, &branches)
        .await?;

    println!("Completed {} branches", results.len());
    for (name, output) in results {
        println!("{}: exit {}", name, output["exit_code"]);
    }

    // All branches auto-cleaned up!
    registry.destroy_all_sandboxes().await?;

    Ok(())
}
```

## Templates

- **coding-agent** (default): 2 vCPU / 2 GiB, minimal Linux with shell tools
- **desktop-agent**: 2 vCPU / 2 GiB, Chromium/VNC for browser automation

Specify via the `template` parameter:

```rust
registry.dispatch(
    "chronovm_create_sandbox",
    json!({
        "name": "browser-agent",
        "template": "desktop-agent"
    })
).await?;
```

## MCP Integration

Use with any MCP-compatible agent (Claude, OpenAI Codex, etc.):

```bash
# Claude Code
claude mcp add chronovm --url https://chronovm.com/mcp

# OpenAI Codex
codex mcp add chronovm --url https://chronovm.com/mcp

# Gemini CLI
gemini extensions install https://github.com/apenugon/chronovm
```

## Environment Variables

- `CHRONOVM_API_KEY`: Bearer token (required)
- `CHRONOVM_BASE_URL`: Custom Edge endpoint (default: `https://chronovm.com`)
- `CHRONOVM_WORKSPACE_DIR`: Default workspace path (default: `/workspace`)

## Wire Conventions

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` (never prefer `daemon.vm_id`)
- **Exec framing**: `__SPIDER_CVM_EXIT__:<code>` sentinel footer
- **Exec parsing**: Both `daemon.clean_stdout` / `daemon.exit_code` and top-level fields
- **Timeout**: `timeout <secs> sh -c 'cd <cwd> && <cmd>'`
- **File I/O**: Base64 round-trip with `mkdir -p "$(dirname ...)"`

## Performance

| Operation | Latency | Notes |
|-----------|---------|-------|
| Create sandbox | ~1.5 s | Boot Linux 6.12 KVM microVM |
| Exec | ~50 ms | In-VM command with sentinel framing |
| Checkpoint | ~7.44 ms | Merkle CoW snapshot |
| Fork | ~11.45 ms | CoW fork, no copy |
| Sleep/Wake | ~100 ms | Hibernate / resume at $0/hr |
| Destroy | ~50 ms | Idempotent (404 = success) |

## Examples

See [packages/spider-agent-chronovm-sandbox/examples/](examples/) for:
- `basic_crawler.rs`: Single-agent web crawl with auth state
- `parallel_research.rs`: 10 concurrent research branches from one checkpoint
- `browser_automation.rs`: `desktop-agent` with Chromium/VNC

## Constraints

- **Pure Rust**: Zero C dependencies, `#![forbid(unsafe_code)]`
- **Zero OpenSSL**: `reqwest` with `rustls-tls` only
- **Tokio runtime**: Required for async I/O
- **MIT License**: Same as upstream `spider-rs/spider`

## Related Crates

- [chronovm](https://crates.io/crates/chronovm): Official ChronoVM SDK
- [maka-chronovm-sandbox](https://crates.io/crates/maka-chronovm-sandbox): Apache Maka adapter
- [thclaws-chronovm-tool](https://crates.io/crates/thclaws-chronovm-tool): thClaws tool adapter

## Links

- **Website**: [chronovm.com](https://chronovm.com)
- **MCP**: `https://chronovm.com/mcp`
- **Docs**: [docs.chronovm.com](https://docs.chronovm.com)
- **Upstream**: [spider-rs/spider](https://github.com/spider-rs/spider) (`crates/spider_agent`)

## License

MIT OR Apache-2.0