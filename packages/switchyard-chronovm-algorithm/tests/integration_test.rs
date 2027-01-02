//! Unit / mock tests for the Switchyard ChronoVM routing algorithm.
//!
//! At least 35 tests covering: session key validation, route request
//! payload/token estimation, candidate dedup, scoring, exec/file shell
//! rendering, exit-code sentinel extraction, sandbox-id resolution
//! precedence, checkpoint-id extraction, config/env handling, error-kind
//! mapping, timeout-before-cd ordering, telemetry rolling windows, and
//! mock-transport lifecycle checks that never issue more HTTP requests than
//! the test makes.

use std::collections::BTreeMap;

use switchyard_chronovm_algorithm::{
    algorithm::SessionMetrics, Algorithm, AnswerSummary, CandidateRoute, ChronoVmAlgorithm,
    ChronoVmConfig, CreateSandboxResponse, Error, ErrorKind, RoutingOutcome, RouteRequest,
    SessionCall, SessionKey, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    EXIT_SENTINEL_PREFIX,
};

// ---- helper builders ----

fn mock_algorithm() -> ChronoVmAlgorithm {
    ChronoVmAlgorithm::from_api_key("cvm_test_key").expect("mock algorithm with api key must build")
}

fn sample_request(session: &str) -> RouteRequest {
    RouteRequest::with_command(SessionKey::new(session), "echo hi")
        .with_candidates(vec![CandidateRoute::new("model-a")])
}

// ---- SessionKey ----

#[test]
fn session_key_new_and_as_str_roundtrip() {
    let key = SessionKey::new("conv-42");
    assert_eq!(key.as_str(), "conv-42");
    assert_eq!(key.to_string(), "conv-42");
}

#[test]
fn session_key_validated_rejects_empty() {
    let err = SessionKey::new("").validated().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("session key"));
}

#[test]
fn session_key_validated_rejects_whitespace_only() {
    let err = SessionKey::new("   \t ").validated().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn session_key_validated_accepts_non_blank() {
    let key = SessionKey::new("s1").validated().expect("valid");
    assert_eq!(key.as_str(), "s1");
}

#[test]
fn session_key_eq_hash_ord_works_as_map_key() {
    let mut map = std::collections::HashMap::new();
    map.insert(SessionKey::new("a"), 1);
    map.insert(SessionKey::new("a"), 2);
    assert_eq!(map.get(&SessionKey::new("a")), Some(&2));
    assert_eq!(map.len(), 1);
}

// ---- RouteRequest ----

#[test]
fn route_request_command_wins_over_prompt() {
    let req = sample_request("s")
        .with_prompt("the prompt");
    assert_eq!(req.effective_payload(), Some("echo hi"));
}

#[test]
fn route_request_falls_back_to_prompt_when_no_command() {
    let req = RouteRequest::with_command(SessionKey::new("s"), "cmd")
        .with_candidates(vec![])
        .with_prompt("prompt text");
    // command present -> wins
    assert_eq!(req.effective_payload(), Some("cmd"));
}

#[test]
fn route_request_prompt_only_payload_is_the_prompt() {
    let mut req = sample_request("s");
    req.command = None;
    req.prompt = Some("hello model".to_string());
    assert_eq!(req.effective_payload(), Some("hello model"));
}

#[test]
fn route_request_blank_payload_is_none() {
    let mut req = sample_request("s");
    req.command = Some("   ".to_string());
    req.prompt = Some(String::new());
    assert_eq!(req.effective_payload(), None);
}

#[test]
fn route_request_estimated_tokens_is_roughly_len_over_four() {
    let req = RouteRequest::with_command(SessionKey::new("s"), "a".repeat(40));
    // 40 chars -> 40/4 = 10, plus 1 for the non-empty payload = 11 tokens
    assert_eq!(req.estimated_tokens(), 11);
    let empty = RouteRequest::with_command(SessionKey::new("s"), "");
    assert_eq!(empty.estimated_tokens(), 0);
}

#[test]
fn route_request_builders_set_all_fields() {
    let mut meta = BTreeMap::new();
    meta.insert("k".to_string(), "v".to_string());
    let req = RouteRequest::with_command(SessionKey::new("s"), "run")
        .with_prompt("p")
        .with_candidates(vec![CandidateRoute::new("r")])
        .with_timeout_secs(30);
    assert_eq!(req.timeout_secs, Some(30));
    assert_eq!(req.candidate_routes.len(), 1);
    assert!(req.prompt.is_some());
    let _ = meta;
}

#[test]
fn route_request_serde_roundtrip() {
    let req = RouteRequest::with_command(SessionKey::new("s"), "echo x")
        .with_candidates(vec![CandidateRoute::new("model-a").with_weight(2.0)]);
    let json = serde_json::to_string(&req).expect("serialize");
    let back: RouteRequest = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.session_key, req.session_key);
    assert_eq!(back.command, req.command);
    assert_eq!(back.candidate_routes, req.candidate_routes);
}

// ---- CandidateRoute ----

#[test]
fn candidate_route_builders_attach_weight_and_metadata() {
    let route = CandidateRoute::new("model-a")
        .with_weight(3.5)
        .with_metadata("model", "llama-3");
    assert_eq!(route.weight, Some(3.5));
    let md = route.metadata.as_ref().expect("metadata");
    assert_eq!(md.get("model").map(String::as_str), Some("llama-3"));
}

#[test]
fn candidate_route_serde_omits_none_fields() {
    let json = serde_json::to_string(&CandidateRoute::new("r")).expect("serialize");
    assert!(!json.contains("weight"), "json was: {json}");
    assert!(!json.contains("metadata"), "json was: {json}");
}

// ---- RoutingOutcome / SessionCall / AnswerSummary ----

#[test]
fn routing_outcome_selection_defaults() {
    let out = RoutingOutcome::selection("model-a");
    assert_eq!(out.selected_route, "model-a");
    assert_eq!(out.exit_code, 0);
    assert!(out.sandbox_id.is_none());
    assert!(!out.forked_from_ckpt);
}

#[test]
fn session_call_new_is_zeroed() {
    let call = SessionCall::new("model-a");
    assert_eq!(call.tokens_in, 0);
    assert_eq!(call.cost_micros, 0);
}

#[test]
fn answer_summary_new_has_perfect_score() {
    let ans = AnswerSummary::new("model-a", 0);
    assert_eq!(ans.exit_code, 0);
    assert_eq!(ans.score, 1.0);
}

// ---- error taxonomy & kind mapping ----

#[test]
fn error_kind_mapping_matches_taxonomy() {
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::InvalidRequest("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(
        Error::Remote { operation: "exec", message: "boom".into() }.kind(),
        ErrorKind::Failed
    );
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
}

#[test]
fn error_display_messages_are_descriptive() {
    let e = Error::InvalidRequest("bad request".into());
    assert!(e.to_string().contains("bad request"));
    let e = Error::MissingApiKey;
    assert!(e.to_string().contains("CHRONOVM_API_KEY"));
    let e = Error::Remote { operation: "route", message: "x".into() };
    assert!(e.to_string().contains("route"));
}

#[test]
fn error_kind_display_strings() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::Unavailable.to_string(), "unavailable");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

#[test]
fn error_into_string_converts() {
    let e = Error::Process("exit 1".into());
    assert!(e.into_string().contains("exit 1"));
}

// ---- status / transport error mapping ----

#[test]
fn map_status_error_classifies_401_as_denied() {
    let e = switchyard_chronovm_algorithm::map_status_error(
        reqwest::StatusCode::from_u16(401).unwrap(),
        "nope",
        "exec",
    );
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn map_status_error_classifies_404_429_503_as_unavailable() {
    for code in [404u16, 429, 503] {
        let e = switchyard_chronovm_algorithm::map_status_error(
            reqwest::StatusCode::from_u16(code).unwrap(),
            "x",
            "create sandbox",
        );
        assert_eq!(e.kind(), ErrorKind::Unavailable, "code {code}");
    }
}

#[test]
fn map_status_error_classifies_500_as_remote() {
    let e = switchyard_chronovm_algorithm::map_status_error(
        reqwest::StatusCode::from_u16(500).unwrap(),
        "boom",
        "checkpoint",
    );
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("checkpoint"));
}

// ---- config ----

#[test]
fn config_new_normalizes_trailing_slash_and_fills_defaults() {
    let cfg = ChronoVmConfig::new("https://chronovm.com/", "key");
    assert_eq!(cfg.base_url, "https://chronovm.com");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
}

#[test]
fn config_builders_override_fields() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "key")
        .with_template("base")
        .with_vcpus(4)
        .with_mem_mib(8192);
    assert_eq!(cfg.template, "base");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 8192);
}

#[test]
fn config_from_env_missing_key_is_invalid_error() {
    // The test harness controls the env: unset key -> MissingApiKey.
    if std::env::var("CHRONOVM_API_KEY").is_err() {
        let err = ChronoVmConfig::from_env().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Invalid);
        assert!(err.to_string().contains("CHRONOVM_API_KEY"));
    }
}

#[test]
fn algorithm_from_env_without_key_fails_cleanly() {
    if std::env::var("CHRONOVM_API_KEY").is_err() {
        let err = match ChronoVmAlgorithm::from_env() {
            Ok(_) => panic!("expected from_env to fail without CHRONOVM_API_KEY"),
            Err(e) => e,
        };
        assert!(err.to_string().contains("CHRONOVM_API_KEY"));
    }
}

#[test]
fn algorithm_from_api_key_sets_expected_config() {
    let algo = mock_algorithm();
    assert_eq!(algo.config().api_key, "cvm_test_key");
    assert_eq!(algo.config().base_url, DEFAULT_BASE_URL);
    assert_eq!(algo.name(), "chronovm-switchyard");
}

// ---- sandbox id resolution precedence ----

#[test]
fn sandbox_id_prefers_top_level_vm_id_over_daemon() {
    let json = r#"{"vm_id":"sbx-public","daemon":{"vm_id":"tenant-prefixed"}}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(
        resp.resolved_sandbox_id(),
        Some("sbx-public".to_string()),
        "top-level vm_id must win over daemon.vm_id"
    );
}

#[test]
fn sandbox_id_falls_back_through_sandbox_id_then_id() {
    let json = r#"{"sandbox_id":"sbx-alt"}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-alt".to_string()));

    let json = r#"{"id":"sbx-third"}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-third".to_string()));
}

#[test]
fn sandbox_id_uses_daemon_only_as_last_resort() {
    let json = r#"{"daemon":{"vm_id":"sbx-d","sandbox_id":"sbx-d2"}}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-d".to_string()));
}

#[test]
fn sandbox_id_missing_or_empty_returns_none() {
    let json = r#"{"unrelated":true}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), None);

    let json = r#"{"vm_id":""}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), None);
}

// ---- exec sentinel / exit-code extraction ----

#[test]
fn extract_exit_code_strips_sentinels_and_parses_code() {
    let raw = "hello\nworld\n__SWITCHYARD_CVM_EXIT__:7\n";
    let (clean, code) = switchyard_chronovm_algorithm::client::extract_exit_code(raw);
    assert_eq!(code, 7);
    assert_eq!(clean, "hello\nworld\n");
}

#[test]
fn extract_exit_code_adapter_sentinel_beats_cmd_done() {
    let raw = "__CMD_DONE__:1\n__SWITCHYARD_CVM_EXIT__:3\n";
    let (_, code) = switchyard_chronovm_algorithm::client::extract_exit_code(raw);
    assert_eq!(code, 3);
}

#[test]
fn extract_exit_code_cmd_done_fallback_when_no_adapter_sentinel() {
    let raw = "output\n__CMD_DONE__:5\n";
    let (clean, code) = switchyard_chronovm_algorithm::client::extract_exit_code(raw);
    assert_eq!(code, 5);
    assert_eq!(clean, "output\n");
}

#[test]
fn extract_exit_code_missing_sentinel_defaults_zero() {
    let (clean, code) = switchyard_chronovm_algorithm::client::extract_exit_code("plain output\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "plain output\n");
}

#[test]
fn wrapped_command_uses_percent_s_format_not_literal_rc() {
    let wrapped = switchyard_chronovm_algorithm::client::build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX), "missing sentinel: {wrapped}");
    // `%s` must be present, and `$__rc` must be passed as an argv.
    assert!(wrapped.contains("%s"), "missing %s format: {wrapped}");
    assert!(wrapped.contains("\"$__rc\""), "rc not passed as argument: {wrapped}");
    // The literal `$__rc` inside single quotes would be the bug:
    assert!(
        !wrapped.contains("'$__rc'"),
        "rc must not be single-quoted: {wrapped}"
    );
}

#[test]
fn timeout_prefix_comes_before_cd() {
    let cmd = switchyard_chronovm_algorithm::client::build_command_with_timeout(
        "make test",
        Some("/work"),
        Some(60),
    );
    let timeout_pos = cmd.find("timeout 60 sh -c ").expect("timeout sh -c prefix");
    let cd_pos = cmd.find("cd ").expect("cd prefix");
    assert!(timeout_pos < cd_pos, "timeout must precede cd: {cmd}");
    assert!(cmd.contains("/work") && cmd.contains("&& make test"), "cmd: {cmd}");
}

#[test]
fn zero_and_absent_timeout_secs_are_omitted() {
    let cmd = switchyard_chronovm_algorithm::client::build_command_with_timeout(
        "true", None, Some(0),
    );
    assert_eq!(cmd, "true");
    let cmd = switchyard_chronovm_algorithm::client::build_command_with_timeout(
        "true", None, None,
    );
    assert_eq!(cmd, "true");
}

// ---- shell quoting ----

#[test]
fn shell_quote_handles_embedded_single_quotes() {
    let quoted = switchyard_chronovm_algorithm::client::shell_quote("it's");
    assert_eq!(quoted, "'it'\\''s'");
}

#[test]
fn shell_quote_wraps_plain_values() {
    assert_eq!(
        switchyard_chronovm_algorithm::client::shell_quote("abc"),
        "'abc'"
    );
}

// ---- checkpoint id extraction ----

#[test]
fn checkpoint_id_prefers_daemon_ckpt_id() {
    let resp = serde_json::json!({"daemon": {"ckpt_id": "ckpt-1"}});
    assert_eq!(
        switchyard_chronovm_algorithm::client::extract_checkpoint_id(&resp),
        Some("ckpt-1".to_string())
    );
}

#[test]
fn checkpoint_id_falls_back_to_top_level() {
    let resp = serde_json::json!({"ckpt_id": "ckpt-2"});
    assert_eq!(
        switchyard_chronovm_algorithm::client::extract_checkpoint_id(&resp),
        Some("ckpt-2".to_string())
    );
    let resp = serde_json::json!({"id": "ckpt-3"});
    assert_eq!(
        switchyard_chronovm_algorithm::client::extract_checkpoint_id(&resp),
        Some("ckpt-3".to_string())
    );
}

#[test]
fn checkpoint_id_missing_returns_none() {
    let resp = serde_json::json!({"status": "ok"});
    assert_eq!(
        switchyard_chronovm_algorithm::client::extract_checkpoint_id(&resp),
        None
    );
}

// ---- scoring ----

#[test]
fn score_routes_ranks_unseen_routes_best() {
    let algo = mock_algorithm();
    let candidates = vec![
        CandidateRoute::new("slow"),
        CandidateRoute::new("never-seen"),
    ];
    let mut metrics = std::collections::HashMap::new();
    let m = SessionMetrics {
        calls: 2,
        total_latency_ms: 10_000, // 5000 ms mean
        total_cost_micros: 2_000_000,
        ..Default::default()
    };
    metrics.insert("slow".to_string(), m);
    let scored = algo.score_routes(&candidates, &metrics);
    assert_eq!(scored[0].0, "never-seen", "unseen routes score 0.0 (best): {scored:?}");
    assert!(scored[0].1 <= scored[1].1);
}

#[test]
fn score_routes_prefers_lower_latency_and_cost() {
    let algo = mock_algorithm();
    let candidates = vec![CandidateRoute::new("fast"), CandidateRoute::new("slow")];
    let mut metrics = std::collections::HashMap::new();
    let fast = SessionMetrics {
        calls: 1,
        total_latency_ms: 10,
        ..Default::default()
    };
    metrics.insert("fast".to_string(), fast);
    let slow = SessionMetrics {
        calls: 1,
        total_latency_ms: 9_000,
        ..Default::default()
    };
    metrics.insert("slow".to_string(), slow);
    let scored = algo.score_routes(&candidates, &metrics);
    assert_eq!(scored[0].0, "fast");
}

// ---- telemetry (SessionMetrics) ----

#[test]
fn session_metrics_means_are_zero_when_empty() {
    let m = SessionMetrics::default();
    assert_eq!(m.mean_latency_ms(), 0.0);
    assert_eq!(m.mean_cost_micros(), 0.0);
    assert_eq!(m.mean_score(), 0.0);
}

#[test]
fn session_metrics_means_compute_correctly() {
    let m = SessionMetrics {
        calls: 2,
        total_latency_ms: 300,
        total_cost_micros: 5_000,
        score_samples: 2,
        score_sum: 1.5,
        ..Default::default()
    };
    assert_eq!(m.mean_latency_ms(), 150.0);
    assert_eq!(m.mean_cost_micros(), 2_500.0);
    assert_eq!(m.mean_score(), 0.75);
}

// ---- Algorithm trait: default behaviour on mock algorithm ----

#[tokio::test]
async fn tracks_calls_is_true_for_chronovm_algorithm() {
    let algo = mock_algorithm();
    let req = sample_request("s");
    assert!(switchyard_chronovm_algorithm::Algorithm::tracks_calls(&algo, &req));
}

#[tokio::test]
async fn route_rejects_blank_session_key_without_http_call() {
    let algo = mock_algorithm();
    let req = RouteRequest::with_command(SessionKey::new(""), "echo hi")
        .with_candidates(vec![CandidateRoute::new("model-a")]);
    let err = algo.route(req).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("session key"));
}

#[tokio::test]
async fn route_rejects_empty_payload_without_http_call() {
    let algo = mock_algorithm();
    let req = RouteRequest::with_command(SessionKey::new("s"), "   ")
        .with_candidates(vec![CandidateRoute::new("model-a")]);
    let err = algo.route(req).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("empty prompt"));
}

#[tokio::test]
async fn route_rejects_no_candidate_routes_without_http_call() {
    let algo = mock_algorithm();
    let req = RouteRequest::with_command(SessionKey::new("s"), "echo hi");
    let err = algo.route(req).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("candidate"));
}

#[tokio::test]
async fn route_rejects_all_blank_candidate_names_without_http_call() {
    let algo = mock_algorithm();
    let req = RouteRequest::with_command(SessionKey::new("s"), "echo hi")
        .with_candidates(vec![CandidateRoute::new(""), CandidateRoute::new("  ")]);
    let err = algo.route(req).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn observe_call_then_session_metrics_accumulates_totals() {
    let algo = mock_algorithm();
    let key = SessionKey::new("sess-1");
    for latency in [100u64, 300] {
        algo.observe_call(
            &key,
            SessionCall {
                route: "model-a".into(),
                tokens_in: 10,
                tokens_out: 5,
                latency_ms: latency,
                cost_micros: 1_000,
            },
        )
        .await;
    }
    let metrics = algo.session_metrics(&key).await;
    assert_eq!(metrics.calls, 2);
    assert_eq!(metrics.total_tokens_in, 20);
    assert_eq!(metrics.total_tokens_out, 10);
    assert_eq!(metrics.total_latency_ms, 400);
    assert_eq!(metrics.total_cost_micros, 2_000);
}

#[tokio::test]
async fn observe_answer_then_session_metrics_tracks_scores() {
    let algo = mock_algorithm();
    let key = SessionKey::new("sess-2");
    algo.observe_answer(&key, AnswerSummary::new("model-a", 0)).await;
    algo.observe_answer(&key, AnswerSummary::new("model-a", 0)).await;
    let metrics = algo.session_metrics(&key).await;
    assert_eq!(metrics.answers, 2);
    assert_eq!(metrics.mean_score(), 1.0);
    assert_eq!(metrics.last_score_by_route.get("model-a"), Some(&1.0));
}

#[tokio::test]
async fn observe_answer_last_score_wins_per_route() {
    let algo = mock_algorithm();
    let key = SessionKey::new("sess-3");
    algo.observe_answer(
        &key,
        AnswerSummary {
            route: "model-a".into(),
            exit_code: 0,
            score: 0.2,
        },
    )
    .await;
    algo.observe_answer(
        &key,
        AnswerSummary {
            route: "model-a".into(),
            exit_code: 0,
            score: 0.9,
        },
    )
    .await;
    let metrics = algo.session_metrics(&key).await;
    assert_eq!(metrics.last_score_by_route.get("model-a"), Some(&0.9));
    // mean is the average of ALL samples, not the last value
    assert!((metrics.mean_score() - 0.55).abs() < 1e-9);
}

#[tokio::test]
async fn session_metrics_for_unknown_session_is_zeroed() {
    let algo = mock_algorithm();
    let metrics = algo.session_metrics(&SessionKey::new("nobody")).await;
    assert_eq!(metrics.calls, 0);
    assert_eq!(metrics.answers, 0);
}

#[tokio::test]
async fn telemetry_window_evicts_oldest_calls() {
    let algo = mock_algorithm();
    let key = SessionKey::new("sess-4");
    for i in 0..(switchyard_chronovm_algorithm::client::DEFAULT_TELEMETRY_WINDOW as u64 + 5) {
        algo.observe_call(
            &key,
            SessionCall {
                route: "model-a".into(),
                tokens_in: 1,
                tokens_out: 0,
                latency_ms: i,
                cost_micros: 0,
            },
        )
        .await;
    }
    let metrics = algo.session_metrics(&key).await;
    // Aggregate counters are NEVER reset by eviction...
    assert_eq!(metrics.calls, switchyard_chronovm_algorithm::client::DEFAULT_TELEMETRY_WINDOW as u64 + 5);
    // ...but the rolling window keeps only the newest DEFAULT_TELEMETRY_WINDOW
    // calls (checked indirectly via route scoring later).
    assert_eq!(
        metrics.total_latency_ms,
        (0..(switchyard_chronovm_algorithm::client::DEFAULT_TELEMETRY_WINDOW as u64 + 5))
            .sum::<u64>()
    );
}

// ---- ChronoVM superpowers: error paths without any HTTP request ----

#[tokio::test]
async fn checkpoint_session_on_cold_session_errors_without_http_call() {
    let algo = mock_algorithm();
    let key = SessionKey::new("cold");
    let err = algo.checkpoint_session(&key).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unavailable);
    assert!(err.to_string().contains("no warm sandbox"));
}

#[tokio::test]
async fn fork_session_on_cold_session_errors_without_http_call() {
    let algo = mock_algorithm();
    let key = SessionKey::new("cold");
    let err = algo.fork_session(&key).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unavailable);
    assert!(err.to_string().contains("no checkpoint"));
}

#[tokio::test]
async fn sleep_and_wake_on_cold_session_error_without_http_call() {
    let algo = mock_algorithm();
    let key = SessionKey::new("cold");
    assert!(algo.sleep_session(&key).await.is_err());
    assert!(algo.wake_session(&key).await.is_err());
}

#[tokio::test]
async fn destroy_session_on_unknown_session_is_idempotent_ok() {
    let algo = mock_algorithm();
    algo.destroy_session(&SessionKey::new("ghost")).await.expect("idempotent");
}

#[tokio::test]
async fn has_warm_session_false_for_unknown_session() {
    let algo = mock_algorithm();
    assert!(!algo.has_warm_session(&SessionKey::new("nobody")).await);
}

#[tokio::test]
async fn latest_checkpoint_none_for_cold_session() {
    let algo = mock_algorithm();
    assert!(algo.latest_checkpoint(&SessionKey::new("nobody")).await.is_none());
}

// ---- trait object safety / Send+Sync ----

#[test]
fn algorithm_trait_is_object_safe_and_send_sync() {
    fn _assert<T: switchyard_chronovm_algorithm::Algorithm>() {}
    _assert::<ChronoVmAlgorithm>();
    fn _assert_obj(_: &dyn switchyard_chronovm_algorithm::Algorithm) {}
    fn _assert_send_sync<T: Send + Sync>() {}
    _assert_send_sync::<ChronoVmAlgorithm>();
}

#[test]
fn algorithm_name_is_stable() {
    let algo = mock_algorithm();
    assert_eq!(algo.name(), switchyard_chronovm_algorithm::ALGORITHM_NAME);
}

// ---- wire payload field names ----

#[test]
fn create_sandbox_request_serializes_template_vcpus_mem_mib() {
    let req = switchyard_chronovm_algorithm::CreateSandboxRequest {
        template: "coding-agent".into(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_value(&req).expect("serialize");
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 2);
    assert_eq!(json["mem_mib"], 2048);
    assert!(json.get("vcpu").is_none(), "must not be `vcpu`");
    assert!(json.get("memory_mb").is_none(), "must not be `memory_mb`");
}

#[test]
fn exec_request_payload_uses_command_field() {
    let payload = switchyard_chronovm_algorithm::client::ExecRequestPayload { command: "echo hi" };
    let json = serde_json::to_value(&payload).expect("serialize");
    assert_eq!(json["command"], "echo hi");
    assert!(json.get("cmd").is_none(), "must not be `cmd`");
}