//! Unit tests for the openbitfun-chronovm-runtime crate.

use openbitfun_chronovm_runtime::{
    client::{
        build_command_with_timeout, build_mkdir_script, build_read_file_script,
        build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
        extract_checkpoint_id, extract_exit_code, is_timeout_exit, shell_quote, ChronoVmConfig,
        CreateSandboxResponse, ExecResponse,
    },
    contract::{
        Error, ErrorKind, PtcExecutionRequest, PtcExecutionResponse, PtcRuntimeAvailability,
        SessionExecutionTarget, SessionExecutionTargetKind, WorkspaceSnapshotRef,
    },
};

#[test]
fn test_chronovm_config_new() {
    let cfg = ChronoVmConfig::new("https://chronovm.com/", "test-key");
    assert_eq!(cfg.base_url, "https://chronovm.com");
    assert_eq!(cfg.api_key, "test-key");
    assert_eq!(cfg.template, "coding-agent");
    assert_eq!(cfg.vcpus, 2);
    assert_eq!(cfg.mem_mib, 2048);
}

#[test]
fn test_chronovm_config_builders() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "key")
        .with_template("custom-template")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/custom/workspace");

    assert_eq!(cfg.template, "custom-template");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workspace_dir, "/custom/workspace");
}

#[test]
fn test_chronovm_config_from_lookup() {
    assert!(ChronoVmConfig::from_lookup("NONEXISTENT_VAR").is_none());
}

#[test]
fn test_session_execution_target_new() {
    let target = SessionExecutionTarget::new(
        "session-1",
        "coding-agent",
        2,
        2048,
        "/workspace",
    );
    assert_eq!(target.id, "session-1");
    assert_eq!(target.template, "coding-agent");
    assert_eq!(target.vcpus, 2);
    assert_eq!(target.mem_mib, 2048);
    assert_eq!(target.workspace_root, "/workspace");
    assert!(target.is_remote());
}

#[test]
fn test_session_execution_target_local() {
    let target = SessionExecutionTarget::local("local-session");
    assert_eq!(target.id, "local-session");
    assert_eq!(target.kind, SessionExecutionTargetKind::Local);
    assert!(!target.is_remote());
}

#[test]
fn test_session_execution_target_kind_serialize() {
    use serde_json;

    let local = SessionExecutionTargetKind::Local;
    let remote = SessionExecutionTargetKind::RemoteMicroVm;

    let local_json = serde_json::to_string(&local).unwrap();
    let remote_json = serde_json::to_string(&remote).unwrap();

    assert_eq!(local_json, "\"local\"");
    assert_eq!(remote_json, "\"remotemicrovm\"");
}

#[test]
fn test_ptc_runtime_availability_serialize() {
    use serde_json;

    let avail = PtcRuntimeAvailability::Available {
        endpoint: "https://chronovm.com".to_string(),
        version: "0.1.0".to_string(),
    };
    let json = serde_json::to_string(&avail).unwrap();
    assert!(json.contains("\"status\":\"available\""));

    let unavail = PtcRuntimeAvailability::Unavailable {
        reason: "API key missing".to_string(),
    };
    let json = serde_json::to_string(&unavail).unwrap();
    assert!(json.contains("\"status\":\"unavailable\""));
}

#[test]
fn test_ptc_execution_request_new() {
    let req = PtcExecutionRequest::new("session-1", "echo hello", "bash");
    assert_eq!(req.session_id, "session-1");
    assert_eq!(req.code, "echo hello");
    assert_eq!(req.language, "bash");
    assert!(req.cwd.is_none());
    assert!(req.env.is_empty());
    assert!(req.timeout_secs.is_none());
    assert!(req.files.is_empty());
}

#[test]
fn test_ptc_execution_request_builders() {
    let req = PtcExecutionRequest::new("s", "code", "python")
        .with_cwd("/custom")
        .with_env("KEY1", "val1")
        .with_env("KEY2", "val2")
        .with_timeout(300)
        .with_file("/workspace/a.txt", b"content".to_vec())
        .with_file("/workspace/b.txt", b"data".to_vec());

    assert_eq!(req.cwd, Some("/custom".to_string()));
    assert_eq!(req.env.len(), 2);
    assert_eq!(req.timeout_secs, Some(300));
    assert_eq!(req.files.len(), 2);
}

#[test]
fn test_ptc_execution_request_validate() {
    let valid = PtcExecutionRequest::new("s", "code", "bash");
    assert!(valid.validate().is_ok());

    let empty_session = PtcExecutionRequest::new("", "code", "bash");
    let err = empty_session.validate().unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    let empty_code = PtcExecutionRequest::new("s", "", "bash");
    let err = empty_code.validate().unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
}

#[test]
fn test_ptc_execution_response_success() {
    let resp = PtcExecutionResponse {
        stdout: "hello".to_string(),
        stderr: String::new(),
        exit_code: 0,
        elapsed_ms: 100,
        sandbox_id: "sbx-123".to_string(),
    };
    assert!(resp.is_success());

    let resp_fail = PtcExecutionResponse {
        stdout: String::new(),
        stderr: "error".to_string(),
        exit_code: 1,
        elapsed_ms: 50,
        sandbox_id: "sbx-123".to_string(),
    };
    assert!(!resp_fail.is_success());
}

#[test]
fn test_workspace_snapshot_ref() {
    let snap = WorkspaceSnapshotRef {
        session_id: "sess-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        checkpoint_id: "ckpt-123".to_string(),
    };
    assert_eq!(snap.session_id, "sess-1");
    assert_eq!(snap.sandbox_id, "sbx-1");
    assert_eq!(snap.checkpoint_id, "ckpt-123");
}

#[test]
fn test_error_kinds() {
    let invalid = Error::Invalid("bad input".to_string());
    assert_eq!(invalid.kind(), ErrorKind::Invalid);

    let denied = Error::Denied("no permission".to_string());
    assert_eq!(denied.kind(), ErrorKind::Denied);

    let unavailable = Error::Unavailable("no capacity".to_string());
    assert_eq!(unavailable.kind(), ErrorKind::Unavailable);

    let unsupported = Error::Unsupported("not implemented".to_string());
    assert_eq!(unsupported.kind(), ErrorKind::Unsupported);

    let terminated = Error::Terminated("VM gone".to_string());
    assert_eq!(terminated.kind(), ErrorKind::Terminated);

    let process = Error::Process("cmd failed".to_string());
    assert_eq!(process.kind(), ErrorKind::Failed);

    let remote = Error::Remote {
        operation: "exec",
        message: "timeout".to_string(),
    };
    assert_eq!(remote.kind(), ErrorKind::Failed);

    let decode = Error::Decode {
        operation: "checkpoint",
        message: "missing field".to_string(),
    };
    assert_eq!(decode.kind(), ErrorKind::Failed);
}

#[test]
fn test_error_into_string() {
    let err = Error::Invalid("test".to_string());
    let s = err.into_string();
    assert!(s.contains("test"));
}

#[test]
fn test_shell_quote_simple() {
    let quoted = shell_quote("hello");
    assert_eq!(quoted, "'hello'");
}

#[test]
fn test_shell_quote_with_single_quote() {
    let quoted = shell_quote("it's");
    assert_eq!(quoted, r"'it'\''s'");
}

#[test]
fn test_shell_quote_with_spaces() {
    let quoted = shell_quote("hello world");
    assert_eq!(quoted, "'hello world'");
}

#[test]
fn test_build_command_with_timeout_no_timeout() {
    let cmd = build_command_with_timeout("echo test", Some("/workspace"), None);
    assert_eq!(cmd, "cd '/workspace' && echo test");
}

#[test]
fn test_build_command_with_timeout_no_cwd() {
    let cmd = build_command_with_timeout("echo test", None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn test_build_command_with_timeout_with_timeout() {
    let cmd = build_command_with_timeout("echo test", Some("/workspace"), Some(30));
    assert!(cmd.starts_with("timeout 30 sh -c '"));
    assert!(cmd.ends_with("'"));
    // The inner command is: cd '/workspace' && echo test
    // which gets shell-quoted inside sh -c.
    let inner = &cmd[18..cmd.len()-1]; // strip 'timeout 30 sh -c ' and trailing quote
    assert!(inner.contains("cd") && inner.contains("/workspace") && inner.contains("echo test"));
}

#[test]
fn test_build_wrapped_command() {
    let wrapped = build_wrapped_command("echo test");
    assert!(wrapped.contains("(echo test)"));
    assert!(wrapped.contains("__rc=$?; printf '\\n__OBF_CVM_EXIT__:%s\\n' \"$__rc\""));
}

#[test]
fn test_build_write_file_script() {
    let script = build_write_file_script("/workspace/test.txt", "SGVsbG8=");
    assert!(script.contains("mkdir -p \"$(dirname '/workspace/test.txt')\""));
    assert!(script.contains("printf '%s' 'SGVsbG8='"));
    assert!(script.contains("base64 -d > '/workspace/test.txt'"));
}

#[test]
fn test_build_read_file_script() {
    let script = build_read_file_script("/workspace/test.txt");
    assert_eq!(script, "base64 '/workspace/test.txt'");
}

#[test]
fn test_build_mkdir_script() {
    let script = build_mkdir_script("/workspace");
    assert_eq!(script, "mkdir -p '/workspace'");
}

#[test]
fn test_extract_exit_code_obf_sentinel() {
    let raw = "hello\nworld\n__OBF_CVM_EXIT__:42\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 42);
    assert!(clean.contains("hello"));
    assert!(clean.contains("world"));
    assert!(!clean.contains("__OBF_CVM_EXIT__"));
}

#[test]
fn test_extract_exit_code_cmd_done_sentinel() {
    let raw = "output\n__CMD_DONE__:137\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 137);
    assert!(clean.contains("output"));
}

#[test]
fn test_extract_exit_code_obf_precedence_over_cmd_done() {
    let raw = "output\n__CMD_DONE__:0\n__OBF_CVM_EXIT__:7\n";
    let (_clean, code) = extract_exit_code(raw);
    assert_eq!(code, 7);
}

#[test]
fn test_extract_exit_code_no_sentinel() {
    let raw = "output\n";
    let (_clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    // (_clean, code) = extract_exit_code(raw);
    // assert!(_clean.contains("output"));
}

#[test]
fn test_encode_decode_base64_roundtrip() {
    let data = b"Hello, World!";
    let encoded = encode_base64(data);
    let decoded = decode_base64_lenient(&encoded).unwrap();
    assert_eq!(decoded, data);
}

#[test]
fn test_decode_base64_lenient_strips_whitespace() {
    let with_spaces = "SGVsbG8gV29ybGQ=";
    let with_newlines = "SGVs\nbG8g\nV29y\nbGQ=";

    let decoded1 = decode_base64_lenient(with_spaces).unwrap();
    let decoded2 = decode_base64_lenient(with_newlines).unwrap();

    assert_eq!(decoded1, decoded2);
    assert_eq!(decoded1, b"Hello World");
}

#[test]
fn test_decode_base64_empty() {
    let decoded = decode_base64_lenient("").unwrap();
    assert_eq!(decoded, b"");
}

#[test]
fn test_extract_checkpoint_id_daemon() {
    let resp = serde_json::json!({
        "daemon": {
            "ckpt_id": "ckpt-123"
        }
    });
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, Some("ckpt-123".to_string()));
}

#[test]
fn test_extract_checkpoint_id_fallback() {
    let resp = serde_json::json!({
        "ckpt_id": "ckpt-456"
    });
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, Some("ckpt-456".to_string()));
}

#[test]
fn test_extract_checkpoint_id_missing() {
    let resp = serde_json::json!({});
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, None);
}

#[test]
fn test_create_sandbox_response_resolved_id() {
    let resp: CreateSandboxResponse = serde_json::from_str(r#"{"vm_id": "sbx-123"}"#).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-123".to_string()));
}

#[test]
fn test_create_sandbox_response_sandbox_id_fallback() {
    let resp: CreateSandboxResponse = serde_json::from_str(r#"{"sandbox_id": "sbx-456"}"#).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-456".to_string()));
}

#[test]
fn test_create_sandbox_response_id_fallback() {
    let resp: CreateSandboxResponse = serde_json::from_str(r#"{"id": "sbx-789"}"#).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-789".to_string()));
}

#[test]
fn test_create_sandbox_response_daemon_fallback() {
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"daemon": {"vm_id": "sbx-daemon"}}"#).unwrap();
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-daemon".to_string()));
}

#[test]
fn test_create_sandbox_response_prefers_top_level_over_daemon() {
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"vm_id": "sbx-top", "daemon": {"vm_id": "sbx-daemon"}}"#).unwrap();
    // Must prefer top-level vm_id, NOT daemon.vm_id.
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-top".to_string()));
}

#[test]
fn test_exec_response_raw_stdout() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"daemon": {"clean_stdout": "clean"}, "stdout": "raw"}"#).unwrap();
    assert_eq!(resp.raw_stdout(), "clean");
}

#[test]
fn test_exec_response_raw_stderr() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"daemon": {"stderr": "daemon-err"}, "stderr": "top-err"}"#).unwrap();
    assert_eq!(resp.raw_stderr(), "daemon-err");
}

#[test]
fn test_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
    assert!(!is_timeout_exit(255));
}

#[test]
fn test_map_status_error_401() {
    let err = openbitfun_chronovm_runtime::client::map_status_error(
        reqwest::StatusCode::UNAUTHORIZED,
        "unauthorized",
        "test-op",
    );
    assert!(matches!(err, Error::Denied(_)));
}

#[test]
fn test_map_status_error_404() {
    let err = openbitfun_chronovm_runtime::client::map_status_error(
        reqwest::StatusCode::NOT_FOUND,
        "not found",
        "test-op",
    );
    assert!(matches!(err, Error::Unavailable(_)));
}

#[test]
fn test_map_status_error_410() {
    let err = openbitfun_chronovm_runtime::client::map_status_error(
        reqwest::StatusCode::GONE,
        "gone",
        "test-op",
    );
    assert!(matches!(err, Error::Terminated(_)));
}

#[test]
fn test_map_status_error_500() {
    let err = openbitfun_chronovm_runtime::client::map_status_error(
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "server error",
        "test-op",
    );
    assert!(matches!(err, Error::Remote { .. }));
}
