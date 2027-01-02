//! Live end-to-end smoke test against the real ChronoVM Edge API.
//! Gated on `CHRONOVM_API_KEY`; run with:
//!   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
//!
//! Exercises the full `Algorithm` contract plus ChronoVM superpowers:
//! route (with candidate fan-out) -> observe_call/observe_answer ->
//! checkpoint_session -> fork_session -> sleep/wake -> ALWAYS destroy all
//! created VMs.

use switchyard_chronovm_algorithm::{
    Algorithm, AnswerSummary, CandidateRoute, ChronoVmAlgorithm, ChronoVmConfig, RouteRequest,
    SessionCall, SessionKey,
};

fn live_algorithm() -> Option<ChronoVmAlgorithm> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let base_url = std::env::var("CHRONOVM_BASE_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://chronovm.com".to_string());
    let algo = ChronoVmAlgorithm::new(ChronoVmConfig::new(base_url, api_key))
        .expect("algorithm");
    Some(algo)
}

#[tokio::test]
#[ignore]
async fn live_routing_full_contract_lifecycle() {
    let Some(algo) = live_algorithm() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Track every VM created so the cleanup block ALWAYS tears them down.
    let mut created: Vec<String> = Vec::new();
    let session = SessionKey::new(format!("live-e2e-{}", std::process::id()));

    // 1. route — candidate fan-out across two routes; one microVM is
    //    provisioned warm for the session and the payload executes on it.
    let request = RouteRequest::with_command(
        session.clone(),
        "echo chronovm-switchyard-live-ok",
    )
    .with_candidates(vec![
        CandidateRoute::new("model-a").with_metadata("model", "live-a"),
        CandidateRoute::new("model-b").with_metadata("model", "live-b"),
    ])
    .with_timeout_secs(120);
    let outcome = algo.route(request).await.expect("route");
    assert!(
        outcome.stdout.contains("chronovm-switchyard-live-ok"),
        "stdout: {}",
        outcome.stdout
    );
    assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
    let sandbox_id = outcome
        .sandbox_id
        .clone()
        .expect("route outcome must carry the sandbox id");
    created.push(sandbox_id.clone());
    assert!(algo.has_warm_session(&session).await, "session must be warm");

    // 2. observe_call / observe_answer — rolling telemetry accumulates.
    algo.observe_call(
        &session,
        SessionCall {
            route: outcome.selected_route.clone(),
            tokens_in: 12,
            tokens_out: 7,
            latency_ms: outcome.elapsed_ms.max(1),
            cost_micros: 250,
        },
    )
    .await;
    algo.observe_answer(
        &session,
        AnswerSummary {
            route: outcome.selected_route.clone(),
            exit_code: 0,
            score: 0.95,
        },
    )
    .await;
    let metrics = algo.session_metrics(&session).await;
    assert_eq!(metrics.calls, 1);
    assert_eq!(metrics.answers, 1);
    assert_eq!(metrics.total_tokens_in, 12);
    assert!((metrics.mean_score() - 0.95).abs() < 1e-9);

    // 3. checkpoint_session — Merkle CoW checkpoint of the warm VM.
    let ckpt_id = algo.checkpoint_session(&session).await.expect("checkpoint_session");
    assert!(!ckpt_id.is_empty(), "checkpoint id must be non-empty");

    // 4. fork_session — CoW clone from the checkpoint; the child VM is
    //    tracked for cleanup even though it was never routed to.
    let fork_id = algo.fork_session(&session).await.expect("fork_session");
    assert!(!fork_id.is_empty(), "fork id must be non-empty");
    assert_ne!(fork_id, sandbox_id, "fork must be a NEW sandbox");
    created.push(fork_id.clone());

    // 5. sleep / wake — hibernate and resume the warm session VM.
    algo.sleep_session(&session).await.expect("sleep_session");
    algo.wake_session(&session).await.expect("wake_session");

    // After wake, the VM must answer exec again (route reuses the warm VM).
    let post_wake = RouteRequest::with_command(session.clone(), "true")
        .with_candidates(vec![CandidateRoute::new("model-a")])
        .with_timeout_secs(60);
    let outcome = algo.route(post_wake).await.expect("route after wake");
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.sandbox_id.as_deref(), Some(sandbox_id.as_str()));

    // 6. ALWAYS destroy: every created VM, warm or forked.
    algo.destroy_session(&session).await.expect("destroy_session");
    for vm in &created {
        if vm == &sandbox_id {
            continue; // already destroyed by destroy_session
        }
        algo.destroy_sandbox_by_id(vm)
            .await
            .unwrap_or_else(|e| {
                eprintln!("cleanup destroy {vm}: {e} (continuing)");
            });
    }

    // Destroy is idempotent: a second call must succeed, not error.
    algo.destroy_session(&session).await.expect("idempotent destroy");
}

#[tokio::test]
#[ignore]
async fn live_route_rejects_blank_session_without_creating_vm() {
    let Some(algo) = live_algorithm() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };
    let request = RouteRequest::with_command(SessionKey::new(""), "echo hi")
        .with_candidates(vec![CandidateRoute::new("model-a")]);
    let err = algo.route(request).await.unwrap_err();
    assert!(err.to_string().contains("session key"));
}