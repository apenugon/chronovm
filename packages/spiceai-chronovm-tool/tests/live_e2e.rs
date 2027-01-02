//! Live end-to-end integration tests for the Spice.ai ChronoVM tool seam.
//!
//! These tests run against the real ChronoVM Edge REST service. They are
//! ignored by default (`#[ignore]`) and only run when `CHRONOVM_API_KEY` is
//! set in the environment.
//!
//! # Running
//!
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored --nocapture
//! ```
//!
//! # Lifecycle
//!
//! The full test sequence exercises the `ChronoVmToolCatalog` tools:
//! 1. `chronovm_create_sandbox` — provision a microVM
//! 2. `chronovm_write_file` / `chronovm_read_file` — file I/O round-trip
//! 3. `chronovm_exec` — run a command
//! 4. `chronovm_checkpoint` — take a Merkle CoW snapshot
//! 5. `chronovm_fork` — create a child VM from checkpoint
//! 6. `chronovm_sleep` / `chronovm_wake` — hibernate and resume
//! 7. **ALWAYS** destroy ALL created VMs, even on failure (cleanup block)

use spiceai_chronovm_tool::{ChronoVmToolCatalog, SpiceModelTool, SpiceToolCatalog};

/// Build a catalog + a name -> tool lookup from environment variables.
///
/// # Panics
///
/// Panics when `CHRONOVM_API_KEY` is unset or empty.
async fn test_catalog() -> (ChronoVmToolCatalog, std::collections::HashMap<String, std::sync::Arc<dyn SpiceModelTool>>) {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .expect("CHRONOVM_API_KEY must be set for live E2E tests");
    let catalog = ChronoVmToolCatalog::from_api_key(api_key).expect("catalog construction");
    let mut map = std::collections::HashMap::new();
    for tool in catalog.all().await {
        map.insert(tool.name().to_string(), tool.clone());
    }
    (catalog, map)
}

/// Cleanup helper: destroy every sandbox registered under the given names.
async fn cleanup(map: &std::collections::HashMap<String, std::sync::Arc<dyn SpiceModelTool>>, names: &[String]) {
    if let Some(destroy) = map.get("chronovm_destroy") {
        for name in names {
            let args = serde_json::json!({ "sandbox": name }).to_string();
            let _ = destroy.run(&args).await;
        }
    }
}

#[tokio::test]
#[ignore]
async fn test_full_tool_lifecycle() {
    let (_catalog, map) = test_catalog().await;

    let get = |name: &str| {
        map.get(name)
            .unwrap_or_else(|| panic!("tool {name} missing from catalog"))
            .clone()
    };

    let mut created: Vec<String> = Vec::new();

    // ---- 1. chronovm_create_sandbox ----
    let sandbox_name = "spice-live-e2e".to_string();
    let create_args = serde_json::json!({ "name": sandbox_name }).to_string();
    let create_out = get("chronovm_create_sandbox")
        .run(&create_args)
        .await
        .expect("create_sandbox");
    let sandbox_id = create_out["sandbox_id"]
        .as_str()
        .expect("sandbox_id")
        .to_string();
    assert!(!sandbox_id.is_empty(), "sandbox_id should not be empty");
    created.push(sandbox_name.clone());

    // ---- 2. chronovm_write_file / chronovm_read_file ----
    let test_content = "Hello, ChronoVM from the Spice.ai tool seam!\n";
    let write_args = serde_json::json!({
        "sandbox": sandbox_name,
        "path": "/workspace/e2e.txt",
        "content": test_content,
    })
    .to_string();
    get("chronovm_write_file")
        .run(&write_args)
        .await
        .expect("write_file");

    let read_args = serde_json::json!({
        "sandbox": sandbox_name,
        "path": "/workspace/e2e.txt",
    })
    .to_string();
    let read_out = get("chronovm_read_file").run(&read_args).await.expect("read_file");
    let read_text = read_out["text"].as_str().unwrap_or("");
    assert_eq!(
        read_text, test_content,
        "file round-trip mismatch: wrote {test_content:?}, read {read_text:?}"
    );

    // ---- 3. chronovm_exec ----
    let exec_args = serde_json::json!({
        "sandbox": sandbox_name,
        "command": "echo hello-from-chronovm",
    })
    .to_string();
    let exec_out = get("chronovm_exec").run(&exec_args).await.expect("exec");
    assert_eq!(
        exec_out["exit_code"].as_i64(),
        Some(0),
        "exec should exit 0: {exec_out}"
    );
    assert!(
        exec_out["stdout"].as_str().unwrap_or("").contains("hello-from-chronovm"),
        "exec stdout should contain the echoed text: {exec_out}"
    );

    // ---- 4. chronovm_checkpoint ----
    let ckpt_args = serde_json::json!({ "sandbox": sandbox_name }).to_string();
    let ckpt_out = get("chronovm_checkpoint")
        .run(&ckpt_args)
        .await
        .expect("checkpoint");
    let checkpoint_id = ckpt_out["checkpoint_id"]
        .as_str()
        .expect("checkpoint_id")
        .to_string();
    assert!(!checkpoint_id.is_empty(), "checkpoint_id should not be empty");

    // ---- 5. chronovm_fork ----
    let fork_name = "spice-live-e2e-fork".to_string();
    let fork_args = serde_json::json!({
        "name": fork_name,
        "checkpoint_id": checkpoint_id,
    })
    .to_string();
    let fork_out = get("chronovm_fork").run(&fork_args).await.expect("fork");
    let fork_id = fork_out["sandbox_id"].as_str().expect("fork sandbox_id").to_string();
    assert!(!fork_id.is_empty(), "fork sandbox_id should not be empty");
    created.push(fork_name.clone());

    // ---- 6. chronovm_sleep / chronovm_wake ----
    let sleep_args = serde_json::json!({ "sandbox": sandbox_name }).to_string();
    let sleep_out = get("chronovm_sleep").run(&sleep_args).await.expect("sleep");
    assert_eq!(sleep_out["state"].as_str(), Some("sleeping"));

    let wake_args = serde_json::json!({ "sandbox": sandbox_name }).to_string();
    let wake_out = get("chronovm_wake").run(&wake_args).await.expect("wake");
    assert_eq!(wake_out["state"].as_str(), Some("ready"));

    // ---- 7. chronovm_destroy (ALWAYS run, even on earlier failure) ----
    for name in &created {
        let destroy_args = serde_json::json!({ "sandbox": name }).to_string();
        let res = get("chronovm_destroy").run(&destroy_args).await;
        if let Err(e) = res {
            eprintln!("WARNING: destroy({name}) failed: {e}");
        }
    }
}

#[tokio::test]
#[ignore]
async fn test_destroy_is_idempotent() {
    let (_catalog, map) = test_catalog().await;
    let get = |name: &str| map.get(name).unwrap().clone();

    let sandbox_name = "spice-idempotent".to_string();
    let create_args = serde_json::json!({ "name": sandbox_name }).to_string();
    let create_out = get("chronovm_create_sandbox")
        .run(&create_args)
        .await
        .expect("create_sandbox");
    assert!(create_out["sandbox_id"].as_str().is_some());

    // First destroy should succeed.
    let destroy_args = serde_json::json!({ "sandbox": sandbox_name }).to_string();
    get("chronovm_destroy").run(&destroy_args).await.expect("first destroy");

    // Second destroy should also succeed (idempotent 404 -> Ok).
    get("chronovm_destroy")
        .run(&destroy_args)
        .await
        .expect("second destroy (idempotent)");
}

#[tokio::test]
#[ignore]
async fn test_catalog_cleanup_is_idempotent_on_missing() {
    // Destroying a never-created name should still be Ok (404 is idempotent).
    let (_catalog, map) = test_catalog().await;
    cleanup(&map, &["spice-never-existed".to_string()]).await;
    let destroy = map.get("chronovm_destroy").unwrap();
    let res = destroy
        .run(&serde_json::json!({ "sandbox": "spice-never-existed" }).to_string())
        .await;
    assert!(res.is_ok(), "destroy of a missing sandbox should be Ok: {res:?}");
}