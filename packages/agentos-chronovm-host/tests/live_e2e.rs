// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
//
// Exercises the full `HostExecution` trait surface plus ChronoVM
// superpowers: create_javascript_context -> start_execution ->
// poll_execution_event -> checkpoint_context -> fork_context ->
// sleep_context/wake_context -> ALWAYS destroy every created VM.

use agentos_chronovm_host::{
    ChronoVmHostExecution, ChronoVmConfig, CreateJavascriptContextRequest, ExecutionEvent,
    GuestRuntime, HostExecution, KillExecutionRequest, ExecutionSignal,
    PollExecutionEventRequest, StartExecutionRequest,
};
use std::collections::HashMap;

fn live_host() -> Option<ChronoVmHostExecution> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key);
    Some(ChronoVmHostExecution::new(cfg).expect("host"))
}

#[tokio::test]
#[ignore]
async fn live_host_execution_lifecycle() {
    let Some(host) = live_host() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // 1. create_javascript_context
    let ctx = host
        .create_javascript_context(CreateJavascriptContextRequest {
            vm_id: "live-vm".to_string(),
            bootstrap_module: None,
        })
        .await
        .expect("create_javascript_context");
    assert!(!ctx.context_id.is_empty());
    assert_eq!(ctx.runtime, GuestRuntime::JavaScript);

    // 2. start_execution
    let started = host
        .start_execution(StartExecutionRequest {
            vm_id: "live-vm".to_string(),
            context_id: ctx.context_id.clone(),
            command: vec!["echo".to_string(), "agentos-live-ok".to_string()],
            env: HashMap::new(),
            cwd: None,
            timeout_secs: Some(60),
        })
        .await
        .expect("start_execution");
    assert!(!started.execution_id.is_empty());

    // 3. poll_execution_event until the terminal event arrives.
    let poll = PollExecutionEventRequest {
        vm_id: "live-vm".to_string(),
        execution_id: started.execution_id.clone(),
    };
    let mut saw_stdout = false;
    let mut exit_code = None;
    for _ in 0..64 {
        match host
            .poll_execution_event(poll.clone())
            .await
            .expect("poll_execution_event")
        {
            Some(ExecutionEvent::Stdout(s)) => {
                assert!(
                    s.contains("agentos-live-ok"),
                    "stdout missing marker: {s}"
                );
                saw_stdout = true;
            }
            Some(ExecutionEvent::Exited { exit_code: code }) => {
                exit_code = Some(code);
                break;
            }
            Some(ExecutionEvent::Killed { signal }) => {
                panic!("unexpected kill with signal {signal}");
            }
            Some(ExecutionEvent::Stderr(_)) | None => {}
        }
    }
    assert!(saw_stdout, "no stdout event observed");
    assert_eq!(exit_code, Some(0), "non-zero exit code");

    // Polling after the terminal event yields None.
    assert!(host
        .poll_execution_event(poll)
        .await
        .expect("poll after terminal")
        .is_none());

    // 4. checkpoint_context
    let ckpt = host
        .checkpoint_context(&ctx.context_id)
        .await
        .expect("checkpoint_context");
    assert!(!ckpt.is_empty());

    // 5. fork_context (from the checkpoint)
    let forked = host
        .fork_context(&ckpt, GuestRuntime::JavaScript)
        .await
        .expect("fork_context");
    assert!(!forked.context_id.is_empty());
    assert_ne!(forked.context_id, ctx.context_id);

    // Verify the fork is alive via a quick execution.
    let fork_exec = host
        .start_execution(StartExecutionRequest {
            vm_id: "live-vm-fork".to_string(),
            context_id: forked.context_id.clone(),
            command: vec!["echo".to_string(), "fork-alive".to_string()],
            env: HashMap::new(),
            cwd: None,
            timeout_secs: Some(60),
        })
        .await
        .expect("fork start_execution");
    let fork_poll = PollExecutionEventRequest {
        vm_id: "live-vm-fork".to_string(),
        execution_id: fork_exec.execution_id.clone(),
    };
    let mut fork_ok = false;
    for _ in 0..64 {
        if let Some(ExecutionEvent::Exited { exit_code: 0 }) = host
            .poll_execution_event(fork_poll.clone())
            .await
            .expect("fork poll")
        {
            fork_ok = true;
            break;
        }
    }
    assert!(fork_ok, "forked VM did not run a command");

    // 6. sleep_context / wake_context on the fork.
    host.sleep_context(&forked.context_id)
        .await
        .expect("sleep_context");
    host.wake_context(&forked.context_id)
        .await
        .expect("wake_context");

    // 7. kill_execution on a fresh execution (signal path coverage).
    let killed_exec = host
        .start_execution(StartExecutionRequest {
            vm_id: "live-vm".to_string(),
            context_id: ctx.context_id.clone(),
            command: vec!["sleep".to_string(), "30".to_string()],
            env: HashMap::new(),
            cwd: None,
            timeout_secs: None,
        })
        .await
        .expect("kill-target start_execution");
    host.kill_execution(KillExecutionRequest {
        vm_id: "live-vm".to_string(),
        execution_id: killed_exec.execution_id.clone(),
        signal: ExecutionSignal::Kill,
    })
    .await
    .expect("kill_execution");

    // 8. ALWAYS destroy every created VM (original + forked).
    host.destroy_context(&ctx.context_id)
        .await
        .expect("destroy original");
    host.destroy_context(&forked.context_id)
        .await
        .expect("destroy fork");
}