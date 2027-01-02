//! Runnable ChronoVM Rust SDK quickstart.
//!
//! Usage:
//!   CHRONOVM_API_KEY=cvm_... cargo run --example quickstart
//!   # Or omit CHRONOVM_API_KEY to mint a 24h $0.25 zero-signup trial key automatically.

use chronovm::{ChronoVmClient, CreateSandboxRequest, ExecRequest};

#[tokio::main]
async fn main() -> Result<(), chronovm::Error> {
    let client = match ChronoVmClient::from_env() {
        Ok(c) => c,
        Err(_) => {
            let anon = ChronoVmClient::new("")?;
            let trial = anon
                .mint_trial_key("chronovm-rust-quickstart", "sdk-quickstart")
                .await?;
            println!(
                "Minted 24h trial key (${:.2} credit, {}h TTL)",
                trial.credit_usd, trial.ttl_hours
            );
            ChronoVmClient::new(&trial.api_key)?
        }
    };

    // 1. Boot a microVM and run a command.
    let base = client
        .create_sandbox(&CreateSandboxRequest {
            template: Some("coding-agent".to_string()),
            vcpus: Some(2),
            mem_mib: Some(2048),
            feedback: None,
        })
        .await?;
    println!("Created sandbox: {} ({:.2} ms)", base.vm_id, base.fork_ms);

    let res = client
        .exec(
            &base.vm_id,
            &ExecRequest {
                cmd: "echo \"base:$(uname -r) vcpus=$(nproc)\"".to_string(),
                idempotency_key: None,
                timeout_secs: Some(30),
            },
        )
        .await?;
    println!("Base exec ({:.2} ms): {}", res.elapsed_ms, res.stdout.trim());

    // 2. Capture a Merkle CoW checkpoint and fork an isolated child VM.
    let ckpt = client.checkpoint(&base.vm_id, Some("quickstart")).await?;
    let child = client.fork(&base.vm_id, &ckpt.checkpoint_id).await?;
    println!(
        "Forked child sandbox: {} from checkpoint {} ({:.2} ms)",
        child.vm_id, ckpt.checkpoint_id, child.fork_ms
    );

    let child_res = client
        .exec(
            &child.vm_id,
            &ExecRequest {
                cmd: "echo fork-isolated-ok".to_string(),
                idempotency_key: None,
                timeout_secs: Some(30),
            },
        )
        .await?;
    println!(
        "Fork exec ({:.2} ms): {}",
        child_res.elapsed_ms,
        child_res.stdout.trim()
    );

    // 3. Tear down both sandboxes cleanly.
    client.destroy(&child.vm_id).await?;
    client.destroy(&base.vm_id).await?;
    println!("Destroyed {} and {}.", child.vm_id, base.vm_id);

    Ok(())
}
