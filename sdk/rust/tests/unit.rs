//! Unit tests for the ChronoVM Rust SDK.

use chronovm::ChronoVmClient;
use chronovm::*;

// ============================================================================
// URL normalization tests
// ============================================================================

#[test]
fn test_url_normalization_strips_trailing_slash() {
    let result = ChronoVmClient::new("test_key");
    assert!(result.is_ok());
    let client = result.unwrap();
    assert_eq!(client.base_url, "https://chronovm.com");
}

#[test]
fn test_url_normalization_handles_no_trailing_slash() {
    let result = ChronoVmClient::with_base_url("https://api.example.com", "test_key");
    assert!(result.is_ok());
    let client = result.unwrap();
    assert_eq!(client.base_url, "https://api.example.com");
}

#[test]
fn test_url_normalization_strips_multiple_slashes() {
    let result = ChronoVmClient::with_base_url("https://example.com///", "test_key");
    assert!(result.is_ok());
    let client = result.unwrap();
    assert_eq!(client.base_url, "https://example.com");
}

#[test]
fn test_url_normalization_http_scheme() {
    let result = ChronoVmClient::with_base_url("http://localhost:8820", "test_key");
    assert!(result.is_ok());
    let client = result.unwrap();
    assert_eq!(client.base_url, "http://localhost:8820");
}

#[test]
fn test_invalid_url_rejected() {
    let result = ChronoVmClient::with_base_url("example.com", "test_key");
    assert!(result.is_err());
    match result {
        Err(Error::InvalidUrl(_)) => {}
        _ => panic!("Expected InvalidUrl error"),
    }
}

#[test]
fn test_invalid_url_empty_scheme() {
    let result = ChronoVmClient::with_base_url("", "test_key");
    assert!(result.is_err());
}

// ============================================================================
// Payload serialization tests
// ============================================================================

#[test]
fn test_create_sandbox_request_minimal() {
    let req = CreateSandboxRequest {
        template: None,
        vcpus: None,
        mem_mib: None,
        feedback: None,
    };

    let json = serde_json::to_string(&req).unwrap();
    assert_eq!(json, "{}");
}

#[test]
fn test_create_sandbox_request_with_all_fields() {
    let req = CreateSandboxRequest {
        template: Some("coding-agent".to_string()),
        vcpus: Some(4),
        mem_mib: Some(8192),
        feedback: Some("Great SDK!".to_string()),
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"template\":\"coding-agent\""));
    assert!(json.contains("\"vcpus\":4"));
    assert!(json.contains("\"mem_mib\":8192"));
    assert!(json.contains("\"feedback\":\"Great SDK!\""));
}

#[test]
fn test_exec_request_minimal() {
    let req = ExecRequest {
        cmd: "echo test".to_string(),
        idempotency_key: None,
        timeout_secs: None,
    };

    let json = serde_json::to_string(&req).unwrap();
    assert_eq!(json, "{\"cmd\":\"echo test\"}");
}

#[test]
fn test_exec_request_with_options() {
    let req = ExecRequest {
        cmd: "ls -la".to_string(),
        idempotency_key: Some("key123".to_string()),
        timeout_secs: Some(60),
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"cmd\":\"ls -la\""));
    assert!(json.contains("\"idempotency_key\":\"key123\""));
    assert!(json.contains("\"timeout_secs\":60"));
}

#[test]
fn test_checkpoint_request_minimal() {
    let req = CheckpointRequest { label: None };
    let json = serde_json::to_string(&req).unwrap();
    assert_eq!(json, "{}");
}

#[test]
fn test_checkpoint_request_with_label() {
    let req = CheckpointRequest {
        label: Some("pre-deploy".to_string()),
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"label\":\"pre-deploy\""));
}

#[test]
fn test_fork_request() {
    let req = ForkRequest {
        checkpoint_id: "ckpt_abc".to_string(),
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"checkpoint_id\":\"ckpt_abc\""));
}

#[test]
fn test_scale_request_minimal() {
    let req = ScaleRequest {
        vcpus: None,
        mem_mib: None,
    };

    let json = serde_json::to_string(&req).unwrap();
    assert_eq!(json, "{}");
}

#[test]
fn test_scale_request_with_fields() {
    let req = ScaleRequest {
        vcpus: Some(8),
        mem_mib: Some(16384),
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"vcpus\":8"));
    assert!(json.contains("\"mem_mib\":16384"));
}

#[test]
fn test_feedback_request_minimal() {
    let req = FeedbackRequest {
        message: "Good work".to_string(),
        rating: None,
        category: None,
        would_pay: None,
        tags: None,
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"message\":\"Good work\""));
    assert!(!json.contains("rating"));
}

#[test]
fn test_feedback_request_full() {
    let req = FeedbackRequest {
        message: "Excellent".to_string(),
        rating: Some(5),
        category: Some("feature".to_string()),
        would_pay: Some(true),
        tags: Some(vec!["sdk".to_string(), "rust".to_string()]),
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"message\":\"Excellent\""));
    assert!(json.contains("\"rating\":5"));
    assert!(json.contains("\"category\":\"feature\""));
    assert!(json.contains("\"would_pay\":true"));
    assert!(json.contains("\"tags\":[\"sdk\",\"rust\"]"));
}

#[test]
fn test_trial_request() {
    let req = TrialRequest {
        agent_name: "test-agent".to_string(),
        purpose: "evaluation".to_string(),
    };

    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("\"agent_name\":\"test-agent\""));
    assert!(json.contains("\"purpose\":\"evaluation\""));
}

// ============================================================================
// Response parsing tests (daemon nested + flat shapes)
// ============================================================================

#[test]
fn test_exec_response_with_daemon() {
    let json = r#"{
        "ok": true,
        "vm_id": "vm_123",
        "daemon": {
            "ok": true,
            "stdout": "Hello\n",
            "stderr": "",
            "exit_code": 0,
            "clean_stdout": "Hello",
            "elapsed_ms": 12.5,
            "merkle_disk_root": "abc123"
        }
    }"#;

    let resp: ExecResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
    assert_eq!(resp.vm_id, "vm_123");
    assert!(resp.daemon.is_some());

    let daemon = resp.daemon.unwrap();
    assert!(daemon.ok);
    assert_eq!(daemon.stdout, "Hello\n");
    assert_eq!(daemon.clean_stdout, Some("Hello".to_string()));
    assert_eq!(daemon.exit_code, Some(0));
    assert_eq!(daemon.elapsed_ms, Some(12.5));
    assert_eq!(daemon.merkle_disk_root, Some("abc123".to_string()));
}

#[test]
fn test_exec_response_flat_shape() {
    let json = r#"{
        "ok": true,
        "vm_id": "vm_456",
        "stdout": "World",
        "stderr": "",
        "exit_code": 0,
        "elapsed_ms": 8.3
    }"#;

    let resp: ExecResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
    assert_eq!(resp.vm_id, "vm_456");
    assert!(resp.daemon.is_none());
    assert_eq!(resp.stdout, Some("World".to_string()));
    assert_eq!(resp.exit_code, Some(0));
    assert_eq!(resp.elapsed_ms, Some(8.3));
}

#[test]
fn test_exec_response_daemon_missing_clean_stdout() {
    let json = r#"{
        "ok": true,
        "vm_id": "vm_789",
        "daemon": {
            "ok": true,
            "stdout": "Raw output",
            "exit_code": 0,
            "elapsed_ms": 5.0
        }
    }"#;

    let resp: ExecResponse = serde_json::from_str(json).unwrap();
    let daemon = resp.daemon.unwrap();
    assert_eq!(daemon.clean_stdout, None);
    assert_eq!(daemon.stdout, "Raw output");
}

#[test]
fn test_create_sandbox_response() {
    let json = r#"{
        "ok": true,
        "vm_id": "vm_new",
        "template": "coding-agent",
        "status": "running",
        "mem_mib": 2048,
        "fork_ms": 7.44,
        "turn": 0,
        "ckpt_id": "ckpt_xyz",
        "merkle_root": "root123"
    }"#;

    let resp: CreateSandboxResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
    assert_eq!(resp.vm_id, "vm_new");
    assert_eq!(resp.fork_ms, 7.44);
}

#[test]
fn test_checkpoint_response() {
    let json = r#"{
        "ok": true,
        "checkpoint_id": "ckpt_new",
        "merkle_root": "root456"
    }"#;

    let resp: CheckpointResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
    assert_eq!(resp.checkpoint_id, "ckpt_new");
}

#[test]
fn test_fork_response() {
    let json = r#"{
        "ok": true,
        "vm_id": "vm_forked",
        "fork_ms": 11.45
    }"#;

    let resp: ForkResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
    assert_eq!(resp.vm_id, "vm_forked");
    assert_eq!(resp.fork_ms, 11.45);
}

#[test]
fn test_scale_response() {
    let json = r#"{
        "ok": true,
        "vm_id": "vm_scaled",
        "vcpus": 4,
        "mem_mib": 8192
    }"#;

    let resp: ScaleResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
    assert_eq!(resp.vcpus, Some(4));
    assert_eq!(resp.mem_mib, Some(8192));
}

#[test]
fn test_sleep_response() {
    let json = r#"{"ok": true, "vm_id": "vm_sleep"}"#;
    let resp: SleepResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
}

#[test]
fn test_wake_response() {
    let json = r#"{"ok": true, "vm_id": "vm_wake"}"#;
    let resp: WakeResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
}

#[test]
fn test_destroy_response() {
    let json = r#"{"ok": true, "vm_id": "vm_destroyed"}"#;
    let resp: DestroyResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
}

#[test]
fn test_feedback_response() {
    let json = r#"{"ok": true}"#;
    let resp: FeedbackResponse = serde_json::from_str(json).unwrap();
    assert!(resp.ok);
}

#[test]
fn test_trial_response() {
    let json = r#"{
        "api_key": "cvm_trk_abc123",
        "credit_usd": 0.25,
        "ttl_hours": 24
    }"#;

    let resp: TrialResponse = serde_json::from_str(json).unwrap();
    assert_eq!(resp.api_key, "cvm_trk_abc123");
    assert_eq!(resp.credit_usd, 0.25);
    assert_eq!(resp.ttl_hours, 24);
}

// ============================================================================
// Error mapping tests
// ============================================================================

#[test]
fn test_error_api_truncation() {
    let long_body = "x".repeat(300);
    let err = Error::api(
        reqwest::StatusCode::BAD_REQUEST,
        "https://example.com/test".to_string(),
        long_body,
    );

    match err {
        Error::Api { body, .. } => {
            assert!(body.len() < 300);
            assert!(body.ends_with("..."));
        }
        _ => panic!("Expected Api error"),
    }
}

#[test]
fn test_error_api_short_body() {
    let err = Error::api(
        reqwest::StatusCode::NOT_FOUND,
        "https://example.com/test".to_string(),
        "not found".to_string(),
    );

    match err {
        Error::Api { body, .. } => {
            assert_eq!(body, "not found");
        }
        _ => panic!("Expected Api error"),
    }
}

#[test]
fn test_error_env_message() {
    let err = Error::Env("CHRONOVM_API_KEY".to_string());
    let msg = err.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
}

#[test]
fn test_error_invalid_url() {
    let err = Error::InvalidUrl("bad url".to_string());
    let msg = err.to_string();
    assert!(msg.contains("bad url"));
}

#[test]
fn test_error_parse_int() {
    let parse_err = "abc".parse::<u32>().unwrap_err();
    let err: Error = parse_err.into();
    let msg = err.to_string();
    assert!(msg.contains("invalid digit"));
}

// ============================================================================
// Exec result extraction tests
// ============================================================================

#[test]
fn test_extract_exec_result_daemon_clean_stdout() {
    let client = ChronoVmClient::new("test_key").unwrap();

    let resp = ExecResponse {
        ok: true,
        vm_id: "vm_test".to_string(),
        daemon: Some(DaemonResult {
            ok: true,
            stdout: "raw output\n".to_string(),
            stderr: "".to_string(),
            exit_code: Some(0),
            clean_stdout: Some("clean output".to_string()),
            elapsed_ms: Some(10.0),
            merkle_disk_root: Some("root123".to_string()),
        }),
        stdout: None,
        stderr: None,
        exit_code: None,
        elapsed_ms: None,
    };

    let result = client.extract_exec_result(&resp);
    assert!(result.ok);
    assert_eq!(result.stdout, "clean output");
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.elapsed_ms, 10.0);
    assert_eq!(result.merkle_root, Some("root123".to_string()));
}

#[test]
fn test_extract_exec_result_daemon_fallback_to_stdout() {
    let client = ChronoVmClient::new("test_key").unwrap();

    let resp = ExecResponse {
        ok: true,
        vm_id: "vm_test".to_string(),
        daemon: Some(DaemonResult {
            ok: true,
            stdout: "fallback stdout".to_string(),
            stderr: "".to_string(),
            exit_code: Some(0),
            clean_stdout: None,
            elapsed_ms: Some(5.0),
            merkle_disk_root: None,
        }),
        stdout: None,
        stderr: None,
        exit_code: None,
        elapsed_ms: None,
    };

    let result = client.extract_exec_result(&resp);
    assert_eq!(result.stdout, "fallback stdout");
}

#[test]
fn test_extract_exec_result_flat_shape() {
    let client = ChronoVmClient::new("test_key").unwrap();

    let resp = ExecResponse {
        ok: true,
        vm_id: "vm_test".to_string(),
        daemon: None,
        stdout: Some("flat output".to_string()),
        stderr: Some("some error".to_string()),
        exit_code: Some(1),
        elapsed_ms: Some(7.5),
    };

    let result = client.extract_exec_result(&resp);
    assert!(result.ok);
    assert_eq!(result.stdout, "flat output");
    assert_eq!(result.stderr, "some error");
    assert_eq!(result.exit_code, 1);
    assert_eq!(result.elapsed_ms, 7.5);
}

#[test]
fn test_extract_exec_result_daemon_failure() {
    let client = ChronoVmClient::new("test_key").unwrap();

    let resp = ExecResponse {
        ok: true,
        vm_id: "vm_test".to_string(),
        daemon: Some(DaemonResult {
            ok: false,
            stdout: "".to_string(),
            stderr: "error".to_string(),
            exit_code: Some(1),
            clean_stdout: None,
            elapsed_ms: None,
            merkle_disk_root: None,
        }),
        stdout: None,
        stderr: None,
        exit_code: None,
        elapsed_ms: None,
    };

    let result = client.extract_exec_result(&resp);
    assert!(!result.ok);
    assert_eq!(result.exit_code, 1);
}

#[test]
fn test_extract_exec_result_defaults() {
    let client = ChronoVmClient::new("test_key").unwrap();

    let resp = ExecResponse {
        ok: true,
        vm_id: "vm_test".to_string(),
        daemon: Some(DaemonResult {
            ok: true,
            stdout: "".to_string(),
            stderr: "".to_string(),
            exit_code: None,
            clean_stdout: None,
            elapsed_ms: None,
            merkle_disk_root: None,
        }),
        stdout: None,
        stderr: None,
        exit_code: None,
        elapsed_ms: None,
    };

    let result = client.extract_exec_result(&resp);
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.elapsed_ms, 0.0);
}