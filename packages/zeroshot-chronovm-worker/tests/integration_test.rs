//! Integration tests for the zeroshot ChronoVM cluster worker backend.
//!
//! These tests run entirely offline with no API key required, covering
//! config construction, shell helpers, base64 round-trips, wire payload
//! serialization, and error taxonomy.

use std::collections::BTreeMap;

use zeroshot_chronovm_worker::{
    client::{
        build_command_with_timeout, build_read_file_script, build_wrapped_command,
        build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
        extract_exit_code, shell_quote, ChronoVmConfig, CreateSandboxRequest,
        CreateSandboxResponse, ExecRequestPayload, ExecResponse, DEFAULT_BASE_URL,
        DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
    },
    contract::{
        worker_backend_name, ArtifactEntry, CheckpointHandle, ClusterWorkerBackend,
        RunObservation, RunRequest, WorkerHandle, WorkerSpec, WorkerState,
        PROTOCOL_BASE_PROFILE, PROTOCOL_NAME, PROTOCOL_VERSION,
        ZEROSHOT_WORKER_BACKEND_NAME,
    },
    error::{Error, ErrorKind},
    worker::{is_timeout_exit, map_status_error, ChronoVmWorkerBackend},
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
    assert!(ChronoVmConfig::from_lookup("NONEXISTENT_VAR_ZS_TEST_12345").is_none());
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
    // The inner `cd '/workspace' && echo hello` gets shell-quoted again
    // for the sh -c argument, so single quotes are escaped.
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
    // Simulates Linux base64 wrapping at 76 columns.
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
fn test_extract_exit_code_with_zs_sentinel() {
    let (stdout, code) = extract_exit_code("output\n__ZS_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert!(stdout.contains("output"));
    assert!(!stdout.contains("__ZS_CVM_EXIT__"));
}

#[test]
fn test_extract_exit_code_zs_takes_precedence() {
    let (stdout, code) = extract_exit_code(
        "output\n__CMD_DONE__:0\n__ZS_CVM_EXIT__:1\n",
    );
    assert_eq!(code, 1);
    assert!(!stdout.contains("__ZS_CVM_EXIT__"));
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
    assert_eq!(resp.extract_sandbox_id(), Some("sandbox-123".to_string()));
}

#[test]
fn test_create_sandbox_response_extract_sandbox_id_sandbox_id() {
    let json = serde_json::json!({"sandbox_id": "sandbox-456"});
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.extract_sandbox_id(), Some("sandbox-456".to_string()));
}

#[test]
fn test_create_sandbox_response_extract_sandbox_id_id() {
    let json = serde_json::json!({"id": "sandbox-789"});
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.extract_sandbox_id(), Some("sandbox-789".to_string()));
}

#[test]
fn test_create_sandbox_response_prefers_vm_id_over_daemon() {
    let json = serde_json::json!({
        "vm_id": "top-level",
        "daemon": {"vm_id": "daemon-level"}
    });
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.extract_sandbox_id(), Some("top-level".to_string()));
}

#[test]
fn test_create_sandbox_response_falls_back_to_daemon() {
    let json = serde_json::json!({
        "daemon": {"vm_id": "daemon-level"}
    });
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.extract_sandbox_id(), Some("daemon-level".to_string()));
}

#[test]
fn test_exec_request_payload_serialization() {
    let payload = ExecRequestPayload {
        command: "echo hello".to_string(),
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
    assert_eq!(resp.stdout(), "hello\n");
    assert_eq!(resp.stderr(), "");
    assert_eq!(resp.exit_code(), 0);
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
            operation: "test",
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

// ---- Contract constant tests ----

#[test]
fn test_protocol_constants() {
    assert_eq!(PROTOCOL_NAME, "openengine.cluster");
    assert_eq!(PROTOCOL_VERSION, "openengine.cluster/v6");
    assert_eq!(PROTOCOL_BASE_PROFILE, "openengine.cluster/base/v1");
}

#[test]
fn test_backend_name() {
    assert_eq!(worker_backend_name(), "chronovm");
    assert_eq!(ZEROSHOT_WORKER_BACKEND_NAME, "chronovm");
}

#[test]
fn test_worker_state_display() {
    assert_eq!(WorkerState::Ready.to_string(), "ready");
    assert_eq!(WorkerState::Sleeping.to_string(), "sleeping");
    assert_eq!(WorkerState::Terminated.to_string(), "terminated");
}

// ---- WorkerSpec builder tests ----

#[test]
fn test_worker_spec_new() {
    let spec = WorkerSpec::new("test-worker");
    assert_eq!(spec.worker_id, "test-worker");
    assert!(spec.template.is_empty());
    assert_eq!(spec.vcpus, 0);
    assert_eq!(spec.mem_mib, 0);
}

#[test]
fn test_worker_spec_builders() {
    let spec = WorkerSpec::new("test")
        .with_template("my-template")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/work")
        .with_env("KEY", "VAL");
    assert_eq!(spec.template, "my-template");
    assert_eq!(spec.vcpus, 4);
    assert_eq!(spec.mem_mib, 4096);
    assert_eq!(spec.workspace_dir, "/work");
    assert_eq!(spec.env.get("KEY").unwrap(), "VAL");
}

// ---- RunRequest builder tests ----

#[test]
fn test_run_request_new() {
    let req = RunRequest::new("worker-1", "echo hello");
    assert_eq!(req.worker_id, "worker-1");
    assert_eq!(req.command, "echo hello");
    assert!(req.cwd.is_none());
    assert!(req.timeout_secs.is_none());
    assert!(req.artifacts_in.is_empty());
}

#[test]
fn test_run_request_builders() {
    let req = RunRequest::new("worker-1", "echo hello")
        .with_cwd("/workspace")
        .with_timeout(60)
        .with_artifact("/input.txt", "aGVsbG8=");
    assert_eq!(req.cwd, Some("/workspace".to_string()));
    assert_eq!(req.timeout_secs, Some(60));
    assert_eq!(req.artifacts_in.len(), 1);
    assert_eq!(req.artifacts_in[0].path, "/input.txt");
}

// ---- RunObservation tests ----

#[test]
fn test_run_observation_is_success() {
    let obs = RunObservation {
        worker_id: "w".to_string(),
        sandbox_id: "s".to_string(),
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
        elapsed_ms: 100,
        artifacts_out: Vec::new(),
    };
    assert!(obs.is_success());

    let obs_fail = RunObservation {
        exit_code: 1,
        ..obs
    };
    assert!(!obs_fail.is_success());
}

// ---- ArtifactEntry tests ----

#[test]
fn test_artifact_entry_serialization() {
    let entry = ArtifactEntry {
        path: "/test.txt".to_string(),
        bytes_base64: "aGVsbG8=".to_string(),
    };
    let json = serde_json::to_value(&entry).unwrap();
    assert_eq!(json["path"], "/test.txt");
    assert_eq!(json["bytes_base64"], "aGVsbG8=");
}

// ---- CheckpointHandle tests ----

#[test]
fn test_checkpoint_handle_serialization() {
    let ckpt = CheckpointHandle {
        worker_id: "w".to_string(),
        sandbox_id: "s".to_string(),
        checkpoint_id: "c".to_string(),
    };
    let json = serde_json::to_value(&ckpt).unwrap();
    assert_eq!(json["worker_id"], "w");
    assert_eq!(json["sandbox_id"], "s");
    assert_eq!(json["checkpoint_id"], "c");
}

// ---- WorkerHandle tests ----

#[test]
fn test_worker_handle_serialization() {
    let handle = WorkerHandle {
        worker_id: "w".to_string(),
        sandbox_id: "s".to_string(),
        protocol_version: PROTOCOL_VERSION.to_string(),
        state: WorkerState::Ready,
    };
    let json = serde_json::to_value(&handle).unwrap();
    assert_eq!(json["worker_id"], "w");
    assert_eq!(json["sandbox_id"], "s");
    assert_eq!(json["protocol_version"], "openengine.cluster/v6");
    assert_eq!(json["state"], "Ready");
}

// ---- Backend construction tests ----

#[test]
fn test_backend_from_api_key() {
    let backend = ChronoVmWorkerBackend::from_api_key("test-key").unwrap();
    assert_eq!(backend.config().api_key, "test-key");
    assert_eq!(backend.backend_name(), "chronovm");
}

#[test]
fn test_backend_default_base_url() {
    let backend = ChronoVmWorkerBackend::from_api_key("key").unwrap();
    assert_eq!(backend.config().base_url, DEFAULT_BASE_URL);
}

// ---- Env var export tests ----

#[test]
fn test_env_exports_are_sorted() {
    let mut env = BTreeMap::new();
    env.insert("ZEBRA".to_string(), "z".to_string());
    env.insert("ALPHA".to_string(), "a".to_string());
    env.insert("MIDDLE".to_string(), "m".to_string());

    let exports: Vec<String> = env
        .iter()
        .map(|(k, v)| format!("export {}={}", shell_quote(k), shell_quote(v)))
        .collect();

    // BTreeMap is sorted, so ALPHA should come first.
    assert!(exports[0].contains("ALPHA"));
    assert!(exports[1].contains("MIDDLE"));
    assert!(exports[2].contains("ZEBRA"));
}