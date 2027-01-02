//! Unit tests for the Dora ChronoVM operator seam.

use dora_chronovm_operator::{
    AsyncDoraOperator, ChronoVmConfig, ChronoVmDoraOperator, ChronoVmEngine, DoraEvent, DoraOutput,
    DoraStatus, Error, OperatorError,
};
use serde_json::json;

// ============================================================================
// Contract tests (DoraEvent, DoraStatus, DoraOutput)
// ============================================================================

#[test]
fn test_dora_status_continue() {
    assert_eq!(DoraStatus::Continue, DoraStatus::Continue);
}

#[test]
fn test_dora_status_stop() {
    assert_eq!(DoraStatus::Stop, DoraStatus::Stop);
}

#[test]
fn test_dora_status_stopall() {
    assert_eq!(DoraStatus::StopAll, DoraStatus::StopAll);
}

#[test]
fn test_dora_event_input_serde() {
    let event = DoraEvent::Input {
        id: "test".to_string(),
        payload: json!({"key": "value"}),
    };
    let serialized = serde_json::to_string(&event).unwrap();
    assert!(serialized.contains("test"));
}

#[test]
fn test_dora_event_inputclosed_serde() {
    let event = DoraEvent::InputClosed {
        id: "closed_port".to_string(),
    };
    let serialized = serde_json::to_string(&event).unwrap();
    assert!(serialized.contains("closed_port"));
}

#[test]
fn test_dora_event_stop_serde() {
    let event = DoraEvent::Stop;
    let serialized = serde_json::to_string(&event).unwrap();
    assert!(!serialized.is_empty());
}

#[test]
fn test_dora_event_error_serde() {
    let event = DoraEvent::Error("boom".to_string());
    let serialized = serde_json::to_string(&event).unwrap();
    assert!(serialized.contains("boom"));
}

#[test]
fn test_dora_output_serde() {
    let output = DoraOutput {
        id: "port".to_string(),
        payload: json!({"result": 42}),
    };
    let serialized = serde_json::to_string(&output).unwrap();
    assert!(serialized.contains("port"));
}

// ============================================================================
// Error taxonomy tests
// ============================================================================

#[test]
fn test_error_invalid() {
    let err = Error::Invalid("bad input".to_string());
    assert_eq!(err.kind(), dora_chronovm_operator::ErrorKind::Invalid);
}

#[test]
fn test_error_denied() {
    let err = Error::Denied("permission".to_string());
    assert_eq!(err.kind(), dora_chronovm_operator::ErrorKind::Denied);
}

#[test]
fn test_error_unavailable() {
    let err = Error::Unavailable("not found".to_string());
    assert_eq!(err.kind(), dora_chronovm_operator::ErrorKind::Unavailable);
}

#[test]
fn test_error_process() {
    let err = Error::Process("command failed".to_string());
    assert_eq!(err.kind(), dora_chronovm_operator::ErrorKind::Failed);
}

#[test]
fn test_error_timeout() {
    let err = Error::Timeout("took too long".to_string());
    assert_eq!(err.kind(), dora_chronovm_operator::ErrorKind::Timeout);
}

#[test]
fn test_error_terminated() {
    let err = Error::Terminated("vm gone".to_string());
    assert_eq!(err.kind(), dora_chronovm_operator::ErrorKind::Terminated);
}

#[test]
fn test_error_missing_api_key() {
    let err = Error::MissingApiKey;
    assert_eq!(err.kind(), dora_chronovm_operator::ErrorKind::Invalid);
    assert!(err.to_string().contains("API key"));
}

#[test]
fn test_operator_error_display() {
    let err = OperatorError::new("something broke");
    assert_eq!(err.0, "something broke");
}

// ============================================================================
// Client config tests
// ============================================================================

#[test]
fn test_chronovm_config_new() {
    let cfg = ChronoVmConfig::new("http://example.com/", "key123");
    assert_eq!(cfg.base_url, "http://example.com");
    assert_eq!(cfg.api_key, "key123");
    assert_eq!(cfg.template, "coding-agent");
}

#[test]
fn test_chronovm_config_from_lookup() {
    std::env::set_var("TEST_KEY_FOO", "bar");
    let val = ChronoVmConfig::from_lookup("TEST_KEY_FOO");
    assert_eq!(val, Some("bar".to_string()));
    std::env::remove_var("TEST_KEY_FOO");
}

#[test]
fn test_chronovm_config_builders() {
    let cfg = ChronoVmConfig::new("http://x", "k")
        .with_template("my-template")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/home/wrk");
    assert_eq!(cfg.template, "my-template");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workspace_dir, "/home/wrk");
}

// ============================================================================
// Shell quoting and command building tests
// ============================================================================

#[test]
fn test_shell_quote_simple() {
    let quoted = dora_chronovm_operator::client::shell_quote("hello");
    assert_eq!(quoted, "'hello'");
}

#[test]
fn test_shell_quote_with_apostrophe() {
    let quoted = dora_chronovm_operator::client::shell_quote("it's");
    assert!(quoted.contains(r"'\''"));
}

#[test]
fn test_build_wrapped_command() {
    let wrapped = dora_chronovm_operator::client::build_wrapped_command("echo hi");
    assert!(wrapped.contains("echo hi"));
    assert!(wrapped.contains("__DORA_CVM_EXIT__"));
    assert!(wrapped.contains("printf"));
}

#[test]
fn test_build_command_with_timeout() {
    let cmd = dora_chronovm_operator::client::build_command_with_timeout(
        "echo hi",
        Some("/tmp"),
        Some(30),
    );
    println!("CMD: {}", cmd);
    assert!(cmd.contains("/tmp"));
    assert!(cmd.contains("timeout 30 sh -c"));
}

#[test]
fn test_build_command_without_timeout() {
    let cmd = dora_chronovm_operator::client::build_command_with_timeout(
        "echo hi",
        Some("/tmp"),
        None,
    );
    println!("CMD_NO_TIMEOUT: {}", cmd);
    assert!(cmd.contains("/tmp"));
    assert!(cmd.contains("echo hi"));
    assert!(!cmd.contains("timeout"));
}

#[test]
fn test_build_write_file_script() {
    let script = dora_chronovm_operator::client::build_write_file_script("/tmp/file.txt", "aGVsbG8=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
}

#[test]
fn test_build_read_file_script() {
    let script = dora_chronovm_operator::client::build_read_file_script("/tmp/file.txt");
    assert_eq!(script, "base64 '/tmp/file.txt'");
}

#[test]
fn test_extract_exit_code_with_sentinel() {
    let raw = "__DORA_CVM_EXIT__:42\n";
    let (_clean, code) = dora_chronovm_operator::client::extract_exit_code(raw);
    assert_eq!(code, 42);
}

#[test]
fn test_extract_exit_code_without_sentinel() {
    let raw = "some output\n";
    let (_clean, code) = dora_chronovm_operator::client::extract_exit_code(raw);
    assert_eq!(code, 0);
}

#[test]
fn test_decode_base64_lenient() {
    let payload = "aGVsbG8=";
    let decoded = dora_chronovm_operator::client::decode_base64_lenient(payload);
    assert_eq!(decoded, Some(b"hello".to_vec()));
}

#[test]
fn test_decode_base64_lenient_with_whitespace() {
    let payload = "aGVs\n bG8=\n";
    let decoded = dora_chronovm_operator::client::decode_base64_lenient(payload);
    assert_eq!(decoded, Some(b"hello".to_vec()));
}

#[test]
fn test_encode_base64() {
    let bytes = b"hello";
    let encoded = dora_chronovm_operator::client::encode_base64(bytes);
    assert_eq!(encoded, "aGVsbG8=");
}

#[test]
fn test_is_timeout_exit() {
    assert!(dora_chronovm_operator::client::is_timeout_exit(124));
    assert!(dora_chronovm_operator::client::is_timeout_exit(137));
    assert!(!dora_chronovm_operator::client::is_timeout_exit(0));
}

#[test]
fn test_extract_checkpoint_id() {
    let resp = json!({"daemon": {"ckpt_id": "ckpt-123"}});
    let id = dora_chronovm_operator::client::extract_checkpoint_id(&resp);
    assert_eq!(id, Some("ckpt-123".to_string()));
}

#[test]
fn test_extract_checkpoint_id_fallback() {
    let resp = json!({"checkpoint_id": "ckpt-456"});
    let id = dora_chronovm_operator::client::extract_checkpoint_id(&resp);
    assert_eq!(id, Some("ckpt-456".to_string()));
}

// ============================================================================
// Engine construction tests
// ============================================================================

#[tokio::test]
async fn test_engine_new() {
    let cfg = ChronoVmConfig::new("http://test.local", "key");
    let engine = ChronoVmEngine::new(cfg);
    assert!(engine.is_ok());
    let e = engine.unwrap();
    assert_eq!(e.config().api_key, "key");
}

#[tokio::test]
async fn test_engine_from_api_key() {
    let engine = ChronoVmEngine::from_api_key("test_key_123");
    assert!(engine.is_ok());
    let e = engine.unwrap();
    assert_eq!(e.config().api_key, "test_key_123");
    assert!(e.config().base_url.contains("chronovm.com"));
}

// ============================================================================
// Operator construction tests
// ============================================================================

#[tokio::test]
async fn test_operator_new() {
    let engine = ChronoVmEngine::from_api_key("key").unwrap();
    let op = ChronoVmDoraOperator::new(engine);
    assert!(op.engine().config().api_key == "key");
}

#[tokio::test]
async fn test_operator_from_api_key() {
    let op = ChronoVmDoraOperator::from_api_key("key456");
    assert!(op.is_ok());
    let operator = op.unwrap();
    assert_eq!(operator.engine().config().api_key, "key456");
}

// ============================================================================
// AsyncDoraOperator trait tests
// ============================================================================

#[tokio::test]
async fn test_on_event_inputclosed() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let event = DoraEvent::InputClosed {
        id: "test_port".to_string(),
    };
    let result = op.on_event(event).await;
    assert!(result.is_ok());
    let (status, outputs) = result.unwrap();
    assert_eq!(status, DoraStatus::Continue);
    assert!(outputs.is_empty());
}

#[tokio::test]
async fn test_on_event_error() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let event = DoraEvent::Error("oops".to_string());
    let result = op.on_event(event).await;
    assert!(result.is_ok());
    let (status, _) = result.unwrap();
    assert_eq!(status, DoraStatus::Stop);
}

#[tokio::test]
async fn test_on_event_stop() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let event = DoraEvent::Stop;
    let result = op.on_event(event).await;
    assert!(result.is_ok());
    let (status, _) = result.unwrap();
    assert_eq!(status, DoraStatus::Stop);
}

#[tokio::test]
async fn test_on_event_unknown_port() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let event = DoraEvent::Input {
        id: "nonexistent_port".to_string(),
        payload: json!({}),
    };
    let result = op.on_event(event).await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].id, "error");
}

// ============================================================================
// Handler dispatch tests (minimal, no remote calls)
// ============================================================================

#[tokio::test]
async fn test_handle_create_sandbox_missing_name() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "create_sandbox".to_string(),
        payload: json!({}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
    assert!(outputs[0].payload.get("error").is_some());
}

#[tokio::test]
async fn test_handle_exec_missing_command() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "exec".to_string(),
        payload: json!({"sandbox": "test"}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
}

#[tokio::test]
async fn test_handle_write_file_missing_path() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "write_file".to_string(),
        payload: json!({"sandbox": "test", "content": "data"}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
}

#[tokio::test]
async fn test_handle_read_file_missing_path() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "read_file".to_string(),
        payload: json!({"sandbox": "test"}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
}

#[tokio::test]
async fn test_handle_checkpoint_missing_sandbox() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "checkpoint".to_string(),
        payload: json!({}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
}

#[tokio::test]
async fn test_handle_fork_missing_checkpoint_id() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "fork".to_string(),
        payload: json!({"name": "child"}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
}

#[tokio::test]
async fn test_handle_sleep_missing_sandbox() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "sleep".to_string(),
        payload: json!({}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
}

#[tokio::test]
async fn test_handle_wake_missing_sandbox() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "wake".to_string(),
        payload: json!({}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
}

#[tokio::test]
async fn test_handle_destroy_missing_sandbox() {
    let op = ChronoVmDoraOperator::from_api_key("k").unwrap();
    let result = op.on_event(DoraEvent::Input {
        id: "destroy".to_string(),
        payload: json!({}),
    })
    .await;
    assert!(result.is_ok());
    let (_, outputs) = result.unwrap();
    assert_eq!(outputs[0].id, "error");
}

// ============================================================================
// Port names constant test
// ============================================================================

#[test]
fn test_dora_operator_ports() {
    let ports = dora_chronovm_operator::DORA_OPERATOR_PORTS;
    assert_eq!(ports.len(), 9);
    assert!(ports.contains(&"create_sandbox"));
    assert!(ports.contains(&"exec"));
    assert!(ports.contains(&"write_file"));
}

// ============================================================================
// Re-export tests
// ============================================================================

#[test]
fn test_contract_reexports() {
    let _event: DoraEvent = DoraEvent::Stop;
    let _status: DoraStatus = DoraStatus::Continue;
    let _output = DoraOutput {
        id: "x".to_string(),
        payload: json!({}),
    };
    let _err = OperatorError::new("test");
}