//! Unit tests for the mistralrs-chronovm-tool crate.
//!
//! These tests run entirely offline with no API key required, covering
//! config construction, shell helpers, base64 round-trips, wire payload
//! serialization, error taxonomy, contract types, and toolkit registration.

use std::sync::Arc;

use mistralrs_chronovm_tool::{
    client::{
        build_command_with_timeout, build_read_file_script, build_wrapped_command,
        build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
        extract_exit_code, shell_quote, ChronoVmConfig, CreateSandboxRequest,
        CreateSandboxResponse, ExecRequestPayload, ExecResponse, DEFAULT_BASE_URL,
        DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
    },
    contract::{
        tool_names, AgentToolkit, AsyncToolCallback, CalledFunction, ToolRegistration, ToolSpec,
    },
    error::{Error, ErrorKind},
    toolkit::{is_timeout_exit, map_status_error, ChronoVmAgentToolkit},
};

// ---- Config tests ----

#[test]
fn test_config_new_sets_defaults() {
    let cfg = ChronoVmConfig::new("https://example.com", "test-key");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.api_key, "test-key");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
}

#[test]
fn test_config_new_trims_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://example.com/", "key");
    assert_eq!(cfg.base_url, "https://example.com");
}

#[test]
fn test_config_builders() {
    let cfg = ChronoVmConfig::new("https://example.com", "key")
        .with_template("my-template")
        .with_vcpus(4)
        .with_mem_mib(4096);
    assert_eq!(cfg.template, "my-template");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
}

#[test]
fn test_config_from_lookup_missing() {
    assert!(ChronoVmConfig::from_lookup("NONEXISTENT_VAR_MRS_TEST_12345").is_none());
}

#[test]
fn test_config_from_env_missing_key() {
    // Ensure the env var is not set for this test.
    std::env::remove_var("CHRONOVM_API_KEY");
    let result = ChronoVmConfig::from_env();
    assert!(result.is_err());
}

// ---- Shell helper tests ----

#[test]
fn test_shell_quote_simple() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn test_shell_quote_with_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn test_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn test_build_command_with_timeout_no_timeout() {
    let cmd = build_command_with_timeout("echo hello", None, None);
    assert_eq!(cmd, "echo hello");
}

#[test]
fn test_build_command_with_timeout_no_cwd() {
    let cmd = build_command_with_timeout("echo hello", None, Some(30));
    assert!(cmd.starts_with("timeout 30 sh -c "));
    assert!(cmd.contains("echo hello"));
}

#[test]
fn test_build_command_with_timeout_with_cwd() {
    let cmd = build_command_with_timeout("echo hello", Some("/workspace"), Some(30));
    assert!(cmd.starts_with("timeout 30 sh -c "));
    assert!(cmd.contains("cd "));
    assert!(cmd.contains("echo hello"));
    assert!(cmd.contains("&&"));
}

#[test]
fn test_build_command_with_timeout_zero_secs_ignored() {
    let cmd = build_command_with_timeout("echo hello", None, Some(0));
    assert_eq!(cmd, "echo hello");
}

#[test]
fn test_build_wrapped_command() {
    let cmd = build_wrapped_command("echo hello");
    assert!(cmd.contains("(echo hello)"));
    assert!(cmd.contains(EXIT_SENTINEL_PREFIX));
    assert!(cmd.contains("%s"));
    assert!(cmd.contains("\"$__rc\""));
}

#[test]
fn test_build_write_file_script() {
    let script = build_write_file_script("/workspace/test.txt", "aGVsbG8=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
    assert!(script.contains("/workspace/test.txt"));
    assert!(script.contains("aGVsbG8="));
}

#[test]
fn test_build_read_file_script() {
    let script = build_read_file_script("/workspace/test.txt");
    assert!(script.starts_with("base64 "));
    assert!(script.contains("/workspace/test.txt"));
}

// ---- Base64 tests ----

#[test]
fn test_encode_base64_empty() {
    assert_eq!(encode_base64(b""), "");
}

#[test]
fn test_encode_base64_simple() {
    assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
}

#[test]
fn test_decode_base64_lenient_empty() {
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
}

#[test]
fn test_decode_base64_lenient_with_whitespace() {
    let payload = "aGVsbG8=\n";
    assert_eq!(decode_base64_lenient(payload), Some(b"hello".to_vec()));
}

#[test]
fn test_decode_base64_lenient_invalid() {
    assert!(decode_base64_lenient("not-valid-base64!!!").is_none());
}

#[test]
fn test_base64_roundtrip() {
    let original = b"Hello, ChronoVM!\nThis is a test.";
    let encoded = encode_base64(original);
    let decoded = decode_base64_lenient(&encoded);
    assert_eq!(decoded, Some(original.to_vec()));
}

// ---- Exit code extraction tests ----

#[test]
fn test_extract_exit_code_no_sentinel() {
    let (stdout, code) = extract_exit_code("hello world");
    assert_eq!(code, 0);
    assert!(stdout.contains("hello world"));
}

#[test]
fn test_extract_exit_code_with_mrs_sentinel() {
    let (stdout, code) = extract_exit_code("output\n__MRS_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert!(stdout.contains("output"));
    assert!(!stdout.contains("__MRS_CVM_EXIT__"));
}

#[test]
fn test_extract_exit_code_mrs_takes_precedence() {
    let (stdout, code) = extract_exit_code(
        "output\n__CMD_DONE__:0\n__MRS_CVM_EXIT__:1\n",
    );
    assert_eq!(code, 1);
    assert!(!stdout.contains("__MRS_CVM_EXIT__"));
    assert!(!stdout.contains("__CMD_DONE__"));
}

#[test]
fn test_extract_exit_code_cmd_done_only() {
    let (stdout, code) = extract_exit_code("output\n__CMD_DONE__:7\n");
    assert_eq!(code, 7);
    assert!(!stdout.contains("__CMD_DONE__"));
}

// ---- is_timeout_exit tests ----

#[test]
fn test_is_timeout_exit_124() {
    assert!(is_timeout_exit(124));
}

#[test]
fn test_is_timeout_exit_137() {
    assert!(is_timeout_exit(137));
}

#[test]
fn test_is_timeout_exit_other() {
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
    assert!(!is_timeout_exit(255));
}

// ---- Wire payload tests ----

#[test]
fn test_create_sandbox_request_serialization() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_value(&req).unwrap();
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 2);
    assert_eq!(json["mem_mib"], 2048);
    // Ensure NOT vcpu or memory_mb
    assert!(json.get("vcpu").is_none());
    assert!(json.get("memory_mb").is_none());
}

#[test]
fn test_create_sandbox_response_extract_sandbox_id_vm_id() {
    let json = serde_json::json!({"vm_id": "sandbox-123"});
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("sandbox-123".to_string()));
}

#[test]
fn test_create_sandbox_response_extract_sandbox_id_sandbox_id() {
    let json = serde_json::json!({"sandbox_id": "sandbox-456"});
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("sandbox-456".to_string()));
}

#[test]
fn test_create_sandbox_response_extract_sandbox_id_id() {
    let json = serde_json::json!({"id": "sandbox-789"});
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("sandbox-789".to_string()));
}

#[test]
fn test_create_sandbox_response_prefers_vm_id_over_daemon() {
    let json = serde_json::json!({
        "vm_id": "top-level",
        "daemon": {"vm_id": "daemon-level"}
    });
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("top-level".to_string()));
}

#[test]
fn test_create_sandbox_response_falls_back_to_daemon() {
    let json = serde_json::json!({
        "daemon": {"vm_id": "daemon-level"}
    });
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("daemon-level".to_string()));
}

#[test]
fn test_exec_request_payload_serialization() {
    let payload = ExecRequestPayload {
        command: "echo hello",
    };
    let json = serde_json::to_value(&payload).unwrap();
    assert_eq!(json["command"], "echo hello");
    // Ensure NOT cmd
    assert!(json.get("cmd").is_none());
}

#[test]
fn test_exec_response_extraction() {
    let json = serde_json::json!({
        "stdout": "hello\n",
        "stderr": "",
        "exit_code": 0
    });
    let resp: ExecResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.raw_stdout(), "hello\n");
    assert_eq!(resp.raw_stderr(), "");
    assert_eq!(resp.daemon_exit_code(), 0);
}

#[test]
fn test_exec_response_daemon_preferred() {
    let json = serde_json::json!({
        "stdout": "top-level",
        "daemon": {"clean_stdout": "daemon-level", "exit_code": 42}
    });
    let resp: ExecResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.raw_stdout(), "daemon-level");
    assert_eq!(resp.daemon_exit_code(), 42);
}

#[test]
fn test_exec_response_into_outcome() {
    let json = serde_json::json!({
        "stdout": "output\n__MRS_CVM_EXIT__:0\n",
        "stderr": "",
    });
    let resp: ExecResponse = serde_json::from_value(json).unwrap();
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 0);
    assert!(outcome.stdout.contains("output"));
    assert!(!outcome.stdout.contains("__MRS_CVM_EXIT__"));
}

// ---- Checkpoint ID extraction tests ----

#[test]
fn test_extract_checkpoint_id_daemon_first() {
    let json = serde_json::json!({
        "daemon": {"ckpt_id": "ckpt-123"},
        "ckpt_id": "fallback"
    });
    assert_eq!(
        extract_checkpoint_id(&json),
        Some("ckpt-123".to_string())
    );
}

#[test]
fn test_extract_checkpoint_id_fallback_to_toplevel() {
    let json = serde_json::json!({"ckpt_id": "ckpt-456"});
    assert_eq!(
        extract_checkpoint_id(&json),
        Some("ckpt-456".to_string())
    );
}

#[test]
fn test_extract_checkpoint_id_missing() {
    let json = serde_json::json!({});
    assert_eq!(extract_checkpoint_id(&json), None);
}

// ---- Error taxonomy tests ----

#[test]
fn test_error_kind_classification() {
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(
        Error::InvalidRequest("test".to_string()).kind(),
        ErrorKind::Invalid
    );
    assert_eq!(Error::Denied("test".to_string()).kind(), ErrorKind::Denied);
    assert_eq!(
        Error::Unavailable("test".to_string()).kind(),
        ErrorKind::Unavailable
    );
    assert_eq!(
        Error::Process("test".to_string()).kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Remote {
            operation: "test".to_string(),
            message: "test".to_string()
        }
        .kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Timeout("test".to_string()).kind(),
        ErrorKind::Timeout
    );
    assert_eq!(
        Error::Terminated("test".to_string()).kind(),
        ErrorKind::Terminated
    );
}

#[test]
fn test_error_into_string() {
    let e = Error::InvalidRequest("test".to_string());
    let s = e.into_string();
    assert!(s.contains("test"));
}

#[test]
fn test_map_status_error_401() {
    let e = map_status_error(
        reqwest::StatusCode::from_u16(401).unwrap(),
        "unauthorized",
        "test",
    );
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn test_map_status_error_404() {
    let e = map_status_error(
        reqwest::StatusCode::from_u16(404).unwrap(),
        "not found",
        "test",
    );
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn test_map_status_error_409() {
    let e = map_status_error(
        reqwest::StatusCode::from_u16(409).unwrap(),
        "conflict",
        "test",
    );
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn test_map_status_error_410() {
    let e = map_status_error(
        reqwest::StatusCode::from_u16(410).unwrap(),
        "gone",
        "test",
    );
    assert_eq!(e.kind(), ErrorKind::Terminated);
}

// ---- Contract type tests ----

#[test]
fn test_tool_names_count() {
    assert_eq!(tool_names().len(), 9);
}

#[test]
fn test_tool_names_content() {
    let names = tool_names();
    assert!(names.contains(&"chronovm_create_sandbox"));
    assert!(names.contains(&"chronovm_exec"));
    assert!(names.contains(&"chronovm_write_file"));
    assert!(names.contains(&"chronovm_read_file"));
    assert!(names.contains(&"chronovm_checkpoint"));
    assert!(names.contains(&"chronovm_fork"));
    assert!(names.contains(&"chronovm_sleep"));
    assert!(names.contains(&"chronovm_wake"));
    assert!(names.contains(&"chronovm_destroy"));
}

#[test]
fn test_called_function_new() {
    let cf = CalledFunction::new("test_tool", r#"{"key":"val"}"#);
    assert_eq!(cf.name, "test_tool");
    assert_eq!(cf.arguments, r#"{"key":"val"}"#);
}

#[test]
fn test_called_function_parse_arguments_valid() {
    let cf = CalledFunction::new("test", r#"{"key":"val"}"#);
    let parsed = cf.parse_arguments().unwrap();
    assert_eq!(parsed["key"], "val");
}

#[test]
fn test_called_function_parse_arguments_invalid() {
    let cf = CalledFunction::new("test", "not json");
    assert!(cf.parse_arguments().is_err());
}

#[test]
fn test_called_function_display() {
    let cf = CalledFunction::new("test", "{}");
    let s = cf.to_string();
    assert!(s.contains("test"));
}

#[test]
fn test_tool_spec_new() {
    let spec = ToolSpec::new(
        "test_tool",
        "A test tool",
        serde_json::json!({"type": "object"}),
    );
    assert_eq!(spec.name, "test_tool");
    assert_eq!(spec.description, "A test tool");
}

#[test]
fn test_tool_spec_display() {
    let spec = ToolSpec::new("test", "desc", serde_json::json!({}));
    let s = spec.to_string();
    assert!(s.contains("test"));
    assert!(s.contains("desc"));
}

#[test]
fn test_tool_registration_new() {
    let spec = ToolSpec::new("test", "desc", serde_json::json!({}));
    let callback: Arc<AsyncToolCallback> = mistralrs_chronovm_tool::contract::sync_tool_callback(|_cf| {
        Ok("result".to_string())
    });
    let reg = ToolRegistration::new(spec, callback);
    assert_eq!(reg.spec.name, "test");
}

#[test]
fn test_tool_registration_debug() {
    let spec = ToolSpec::new("test", "desc", serde_json::json!({}));
    let callback: Arc<AsyncToolCallback> = mistralrs_chronovm_tool::contract::sync_tool_callback(|_cf| {
        Ok("result".to_string())
    });
    let reg = ToolRegistration::new(spec, callback);
    let debug_str = format!("{reg:?}");
    assert!(debug_str.contains("ToolRegistration"));
    assert!(debug_str.contains("AsyncToolCallback"));
}

#[test]
fn test_sync_tool_callback() {
    let callback = mistralrs_chronovm_tool::contract::sync_tool_callback(|cf| {
        Ok(format!("echo {}", cf.arguments))
    });
    let cf = CalledFunction::new("test", "hello");
    let result = callback(cf).await_ok();
    assert!(result.is_ok());
}

#[test]
fn test_async_tool_callback() {
    let callback = mistralrs_chronovm_tool::contract::async_tool_callback(|cf| async move {
        Ok(format!("async {}", cf.arguments))
    });
    let cf = CalledFunction::new("test", "world");
    let result = callback(cf).await_ok();
    assert!(result.is_ok());
}

// ---- Toolkit construction tests ----

#[test]
fn test_toolkit_from_api_key() {
    let toolkit = ChronoVmAgentToolkit::from_api_key("test-key").unwrap();
    assert_eq!(toolkit.config().api_key, "test-key");
}

#[test]
fn test_toolkit_default_base_url() {
    let toolkit = ChronoVmAgentToolkit::from_api_key("key").unwrap();
    assert_eq!(toolkit.config().base_url, DEFAULT_BASE_URL);
}

#[test]
fn test_toolkit_register_all_returns_9_tools() {
    let toolkit = ChronoVmAgentToolkit::from_api_key("test-key").unwrap();
    let registrations = toolkit.register_all();
    assert_eq!(registrations.len(), 9);
}

#[test]
fn test_toolkit_register_all_tool_names_match() {
    let toolkit = ChronoVmAgentToolkit::from_api_key("test-key").unwrap();
    let registrations = toolkit.register_all();
    let mut names: Vec<&str> = registrations.iter().map(|r| r.spec.name.as_str()).collect();
    names.sort();
    let mut expected: Vec<&str> = tool_names().to_vec();
    expected.sort();
    assert_eq!(names, expected);
}

#[test]
fn test_toolkit_register_all_specs_have_descriptions() {
    let toolkit = ChronoVmAgentToolkit::from_api_key("test-key").unwrap();
    let registrations = toolkit.register_all();
    for reg in &registrations {
        assert!(!reg.spec.description.is_empty(), "tool {} has empty description", reg.spec.name);
    }
}

#[test]
fn test_toolkit_register_all_specs_have_parameters() {
    let toolkit = ChronoVmAgentToolkit::from_api_key("test-key").unwrap();
    let registrations = toolkit.register_all();
    for reg in &registrations {
        assert!(reg.spec.parameters.is_object(), "tool {} has non-object parameters", reg.spec.name);
        assert!(reg.spec.parameters.get("type").is_some(), "tool {} parameters missing 'type'", reg.spec.name);
    }
}

#[test]
fn test_toolkit_dispatch_unknown_tool() {
    let toolkit = ChronoVmAgentToolkit::from_api_key("test-key").unwrap();
    let cf = CalledFunction::new("nonexistent_tool", "{}");
    let result = toolkit.dispatch(cf);
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

// ---- ErrorKind display tests ----

#[test]
fn test_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::Unavailable.to_string(), "unavailable");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::Terminated.to_string(), "terminated");
}

// ---- Sentinel constant tests ----

#[test]
fn test_exit_sentinel_prefix() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__MRS_CVM_EXIT__:");
}

// ---- ExecOutcome tests ----

#[test]
fn test_exec_outcome_is_success() {
    let outcome = mistralrs_chronovm_tool::client::ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(outcome.is_success());

    let outcome_fail = mistralrs_chronovm_tool::client::ExecOutcome {
        exit_code: 1,
        ..outcome
    };
    assert!(!outcome_fail.is_success());
}

// Helper trait for awaiting in tests
trait AwaitOk {
    fn await_ok(self) -> Result<String, Error>;
}

impl<F: std::future::Future<Output = Result<String, Error>>> AwaitOk for F {
    fn await_ok(self) -> Result<String, Error> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(self)
    }
}