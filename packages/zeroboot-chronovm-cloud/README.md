# zeroboot-chronovm-cloud

Pure-Rust community adapter crate for [zerobootdev/zeroboot](https://github.com/zerobootdev/zeroboot): offload sub-millisecond CoW VM sandboxes into ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs as cloud overflow and 32-vCPU burst for local Zeroboot CoW workflows.

## Quickstart

```rust
use zeroboot_chronovm_cloud::{
    ChronoVmZerobootCloud, ZerobootCloudProvider, ZerobootVmSpec, CowForkBatch,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Zero-signup trial key:
    //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
    //     -H "Content-Type: application/json" \
    //     -d '{"agent_name":"zeroboot-agent","purpose":"cow-fork"}'
    let provider = ChronoVmZerobootCloud::from_api_key("cvm_trk_demo_key")?;

    // Boot a VM from template.
    let spec = ZerobootVmSpec::lightweight("agent-1", "coding-agent");
    let sandbox_id = provider.boot_template(&spec).await?;

    // Execute a command.
    let stdout = provider
        .exec_in_vm("agent-1", "echo hello zeroboot")
        .await?;
    println!("{}", stdout);

    // Upload and download an artifact.
    provider
        .upload_file("agent-1", "/workspace/task.py", b"print('zeroboot')")
        .await?;
    let data = provider
        .download_file("agent-1", "/workspace/task.py")
        .await?;

    // Checkpoint for parallel CoW fork (Merkle CoW).
    let ckpt_id = provider.capture_cow_base("agent-1").await?;

    // Fork 2 parallel CoW clones.
    let batch = CowForkBatch::new(
        ckpt_id,
        vec!["clone-1".to_string(), "clone-2".to_string()],
        2,
        2048,
    );
    let results = provider.fork_cow_batch(&batch).await?;
    assert!(results.iter().all(|r| r.success));

    // Freeze idle VM at $0/hr.
    provider.freeze_idle("agent-1").await?;
    provider.thaw_vm("agent-1").await?;

    // Tear down.
    provider.destroy_all().await?;
    Ok(())
}
```

## Local vs Cloud CoW Burst

Zeroboot's hybrid architecture keeps lightweight workloads on the local CoW host and offloads burst workloads into ChronoVM cloud microVMs with sub-12ms fork times:

| Metric | Local Zeroboot CoW | ChronoVM Cloud Burst |
|--------|-------------------|----------------------|
| **Boot time** | Sub-millisecond (in-process CoW) | ~12.5ms (bare-metal AMD Zen 5 KVM) |
| **Fork time** | Sub-millisecond | ~11.5ms (Merkle CoW checkpoint) |
| **Checkpoint** | N/A (implicit) | ~7.4ms |
| **vCPU ceiling** | Host-dependent (typically 8-16) | 32-vCPU burst (Pro tier) |
| **Memory ceiling** | Host RAM | 32 GiB+ (on-demand) |
| **Cost** | $0 (local) | $0.25 trial → $29/mo Builder (32 concurrent VMs) |
| **Isolation** | Process-level | KVM hardware (Linux 6.12) |
| **Best for** | Lightweight agents, tight iteration | Untrusted code, burst builds, 8+ parallel forks |

### Overflow Policy

Use the `OverflowPolicy` router to deterministically decide when to offload:

```rust
use zeroboot_chronovm_cloud::{OverflowPolicy, ZerobootVmSpec};

let policy = OverflowPolicy::default();
let spec = ZerobootVmSpec::lightweight("agent", "coding-agent");

let result = policy.decide(&spec, 
    /* burst_mode */ false,
    /* cloud_only */ false,
    /* swarm_fanout */ Some(2)
);

if result.should_overflow() {
    // Route to ChronoVM cloud burst
    println!("Cloud: {}", result.reason.as_str());
} else {
    // Stay local
    println!("Local: {}", result.reason.as_str());
}
```

Default policy offloads when:
- vCPU demand > 4
- Memory demand > 8 GiB
- Swarm fanout > 8 parallel forks
- Burst mode explicitly requested
- Cloud-only override set

## Live Test Instructions

Run the full lifecycle E2E test with a real ChronoVM API key:

```bash
export CHRONOVM_API_KEY="cvm_trk_..."
cargo test --test live_e2e -- --ignored
```

This test exercises:
1. **boot_template**: Create a KVM microVM from template
2. **upload_file**: Base64-encoded file transfer into the VM
3. **exec_in_vm**: Run commands with sentinel-framed exit codes
4. **download_file**: Base64-encoded file extraction from the VM
5. **capture_cow_base**: Merkle CoW checkpoint (~7.4ms)
6. **fork_cow_batch**: 2 parallel CoW forks (~11.5ms each)
7. **freeze_idle/thaw_vm**: Sleep at $0/hr and wake
8. **destroy_all**: Idempotent teardown (404 treated as success)

## Features

- **Zero unsafe code**: `#![forbid(unsafe_code)]`
- **Zero OpenSSL**: `reqwest` with `rustls-tls` (no system OpenSSL dependency)
- **Comprehensive error taxonomy**: `Invalid`, `Overflow`, `Denied`, `Unavailable`, `Timeout`, etc.
- **Deterministic routing**: Pure overflow policy with exact reasons
- **Base64 file I/O**: Whitespace-tolerant decode for guest `base64` wrapping
- **Sentinel exit codes**: Extract exit codes from guest daemon output
- **Parallel fork batches**: Isolated engine clones for N-way CoW forks
- **55+ unit tests**: Spec validation, routing, serde, shell quoting, env exports, sentinel extraction, base64 I/O, error mapping, config builders, offline engine/provider behavior

## License

Apache-2.0

## Links

- [ChronoVM](https://chronovm.com) — Bare-metal AMD Zen 5 Linux 6.12 KVM microVM cloud
- [Zeroboot](https://github.com/zerobootdev/zeroboot) — Sub-millisecond CoW VM orchestrator
- [Trial API Key](https://chronovm.com/edge/v1/agent/trial) — Zero-signup, 24h, $0.25 credit