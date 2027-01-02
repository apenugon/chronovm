//! Unit tests for thclaws-chronovm-tool: tool schemas, approval gating, audit
//! metadata, parallelism hints, `ChronoVmToolset` registration, client framing,
//! base64, and error handling.

#![forbid(unsafe_code)]

use std::sync::Arc;

use serde_json::json;
use thclaws_chronovm_tool::{
    client,
    contract::{AuditSummary, AuditToolKind, OffBox, Tool},
    tools::{
        CheckpointTool, CreateSandboxTool, DestroyTool, ExecTool, ForkTool, ReadFileTool,
        SleepTool, WakeTool, WriteFileTool,
    },
    ChronoVmConfig, ChronoVmEngine, ChronoVmToolset, Error, ErrorKind,
};

fn test_engine() -> Arc<ChronoVmEngine> {
    Arc::new(
        ChronoVmEngine::from_api_key("test-key")
            .expect("engine build"),
    )
}

// ---- Client framing tests ----

#[test]
fn test_shell_quote_basic() {
    assert_eq!(client::shell_quote("hello"), "'hello'");
    assert_eq!(client::shell_quote(""), "''");
}

#[test]
fn test_shell_quote_single_quotes() {
    assert_eq!(client::shell_quote("it's"), r"'it'\''s'");
    assert_eq!(client::shell_quote("'''"), r"''\'''\'''\'''");
}

#[test]
fn test_build_command_no_timeout() {
    let cmd = client::build_command_with_timeout("echo test", None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn test_build_command_with_cwd() {
    let cmd = client::build_command_with_timeout("ls", Some("/tmp"), None);
    assert_eq!(cmd, "cd '/tmp' && ls");
}

#[test]
fn test_build_command_with_timeout() {
    let cmd = client::build_command_with_timeout("sleep 10", None, Some(30));
    assert_eq!(cmd, "timeout 30 sh -c 'sleep 10'");
}

#[test]
fn test_build_command_cwd_and_timeout() {
    let cmd = client::build_command_with_timeout("ls", Some("/home"), Some(60));
    assert!(cmd.starts_with("timeout 60 sh -c '"));
    // The inner command gets shell-quoted, so single quotes inside are escaped as '\''
    assert!(cmd.contains(r"cd '\''/home'\'' && ls"));
}

#[test]
fn test_build_wrapped_command_sentinel() {
    let wrapped = client::build_wrapped_command("echo hello");
    assert!(wrapped.contains("__THCLAWS_CVM_EXIT__:"));
    assert!(wrapped.contains("echo hello"));
    assert!(wrapped.contains("__rc=$?"));
}

#[test]
fn test_extract_exit_code_no_sentinel() {
    let (clean, code) = client::extract_exit_code("line1\nline2\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "line1\nline2\n");
}

#[test]
fn test_extract_exit_code_with_sentinel() {
    let (clean, code) = client::extract_exit_code("output\n__THCLAWS_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean, "output\n");
}

#[test]
fn test_extract_exit_code_sentinel_only() {
    let (clean, code) = client::extract_exit_code("__THCLAWS_CVM_EXIT__:7\n");
    assert_eq!(code, 7);
    assert_eq!(clean, "");
}

#[test]
fn test_build_write_file_script() {
    let script = client::build_write_file_script("/workspace/test.txt", "SGVsbG8=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
    assert!(script.contains("/workspace/test.txt"));
    assert!(script.contains("SGVsbG8="));
}

#[test]
fn test_build_read_file_script() {
    let script = client::build_read_file_script("/workspace/test.txt");
    assert_eq!(script, "base64 '/workspace/test.txt'");
}

#[test]
fn test_build_mkdir_script() {
    let script = client::build_mkdir_script("/workspace");
    assert_eq!(script, "mkdir -p '/workspace'");
}

#[test]
fn test_is_timeout_exit() {
    assert!(client::is_timeout_exit(124));
    assert!(client::is_timeout_exit(137));
    assert!(!client::is_timeout_exit(0));
    assert!(!client::is_timeout_exit(1));
    assert!(!client::is_timeout_exit(42));
}

// ---- Base64 tests ----

#[test]
fn test_encode_base64() {
    assert_eq!(client::encode_base64(b"hello"), "aGVsbG8=");
    assert_eq!(client::encode_base64(b""), "");
}

#[test]
fn test_decode_base64_lenient_basic() {
    assert_eq!(client::decode_base64_lenient("aGVsbG8="), Some(b"hello".to_vec()));
}

#[test]
fn test_decode_base64_lenient_empty() {
    assert_eq!(client::decode_base64_lenient(""), Some(vec![]));
    assert_eq!(client::decode_base64_lenient("   "), Some(vec![]));
}

#[test]
fn test_decode_base64_lenient_whitespace() {
    // Standard base64 with newlines/whitespace
    assert_eq!(
        client::decode_base64_lenient("aGVs\nbG8=\n"),
        Some(b"hello".to_vec())
    );
}

#[test]
fn test_decode_base64_lenient_invalid() {
    assert_eq!(client::decode_base64_lenient("not!valid!base64"), None);
}

// ---- Checkpoint id extraction ----

#[test]
fn test_extract_checkpoint_id_daemon_first() {
    let resp = json!({"daemon": {"ckpt_id": "ckpt-123"}, "ckpt_id": "ckpt-456"});
    assert_eq!(client::extract_checkpoint_id(&resp), Some("ckpt-123".to_string()));
}

#[test]
fn test_extract_checkpoint_id_top_level() {
    let resp = json!({"ckpt_id": "ckpt-789"});
    assert_eq!(client::extract_checkpoint_id(&resp), Some("ckpt-789".to_string()));
}

#[test]
fn test_extract_checkpoint_id_checkpoint_id_fallback() {
    let resp = json!({"checkpoint_id": "cp-111"});
    assert_eq!(client::extract_checkpoint_id(&resp), Some("cp-111".to_string()));
}

#[test]
fn test_extract_checkpoint_id_id_fallback() {
    let resp = json!({"id": "xyz"});
    assert_eq!(client::extract_checkpoint_id(&resp), Some("xyz".to_string()));
}

#[test]
fn test_extract_checkpoint_id_missing() {
    let resp = json!({"foo": "bar"});
    assert_eq!(client::extract_checkpoint_id(&resp), None);
}

// ---- Tool schema tests ----

#[test]
fn test_create_sandbox_schema() {
    let tool = CreateSandboxTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_create_sandbox");
    let schema = tool.input_schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["name"].is_object());
    assert!(schema["properties"]["template"].is_object());
    assert!(schema["properties"]["vcpus"].is_object());
    assert!(schema["properties"]["mem_mib"].is_object());
    assert_eq!(schema["required"], json!(["name"]));
}

#[test]
fn test_exec_tool_schema() {
    let tool = ExecTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_exec");
    let schema = tool.input_schema();
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"]["sandbox_id"].is_object());
    assert!(schema["properties"]["command"].is_object());
    assert!(schema["properties"]["cwd"].is_object());
    assert!(schema["properties"]["timeout_secs"].is_object());
    assert_eq!(schema["required"], json!(["sandbox_id", "command"]));
}

#[test]
fn test_write_file_tool_schema() {
    let tool = WriteFileTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_write_file");
    let schema = tool.input_schema();
    assert_eq!(schema["required"], json!(["sandbox_id", "path", "content_b64"]));
}

#[test]
fn test_read_file_tool_schema() {
    let tool = ReadFileTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_read_file");
    let schema = tool.input_schema();
    assert_eq!(schema["required"], json!(["sandbox_id", "path"]));
}

#[test]
fn test_checkpoint_tool_schema() {
    let tool = CheckpointTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_checkpoint");
    let schema = tool.input_schema();
    assert_eq!(schema["required"], json!(["sandbox_id"]));
}

#[test]
fn test_fork_tool_schema() {
    let tool = ForkTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_fork");
    let schema = tool.input_schema();
    assert_eq!(schema["required"], json!(["ckpt_id"]));
}

#[test]
fn test_sleep_tool_schema() {
    let tool = SleepTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_sleep");
    let schema = tool.input_schema();
    assert_eq!(schema["required"], json!(["sandbox_id"]));
}

#[test]
fn test_wake_tool_schema() {
    let tool = WakeTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_wake");
    let schema = tool.input_schema();
    assert_eq!(schema["required"], json!(["sandbox_id"]));
}

#[test]
fn test_destroy_tool_schema() {
    let tool = DestroyTool::new(test_engine());
    assert_eq!(tool.name(), "chronovm_destroy");
    let schema = tool.input_schema();
    assert_eq!(schema["required"], json!(["sandbox_id"]));
}

// ---- Approval, audit, parallelism, off_box tests ----

#[test]
fn test_create_sandbox_approval() {
    let tool = CreateSandboxTool::new(test_engine());
    assert!(tool.requires_approval(&json!({"name": "test"})));
    let summary = tool.approval_summary(&json!({"name": "test"}));
    assert!(summary.is_some());
    assert!(summary.unwrap().contains("test"));
}

#[test]
fn test_exec_approval() {
    let tool = ExecTool::new(test_engine());
    assert!(tool.requires_approval(&json!({"sandbox_id": "vm1", "command": "ls"})));
    let summary = tool.approval_summary(&json!({"sandbox_id": "vm1", "command": "ls"}));
    assert!(summary.is_some());
    let s = summary.unwrap();
    assert!(s.contains("vm1"));
    assert!(s.contains("ls"));
}

#[test]
fn test_read_file_no_approval() {
    let tool = ReadFileTool::new(test_engine());
    assert!(!tool.requires_approval(&json!({"sandbox_id": "vm1", "path": "/test"})));
    assert!(tool.approval_summary(&json!({"sandbox_id": "vm1", "path": "/test"})).is_none());
}

#[test]
fn test_read_file_parallelizable() {
    let tool = ReadFileTool::new(test_engine());
    assert!(tool.parallelizable());
}

#[test]
fn test_checkpoint_parallelizable() {
    let tool = CheckpointTool::new(test_engine());
    assert!(tool.parallelizable());
}

#[test]
fn test_mutating_tools_not_parallelizable() {
    let engine = test_engine();
    assert!(!CreateSandboxTool::new(Arc::clone(&engine)).parallelizable());
    assert!(!ExecTool::new(Arc::clone(&engine)).parallelizable());
    assert!(!WriteFileTool::new(Arc::clone(&engine)).parallelizable());
    assert!(!ForkTool::new(Arc::clone(&engine)).parallelizable());
    assert!(!SleepTool::new(Arc::clone(&engine)).parallelizable());
    assert!(!WakeTool::new(Arc::clone(&engine)).parallelizable());
    assert!(!DestroyTool::new(Arc::clone(&engine)).parallelizable());
}

#[test]
fn test_all_tools_cloud_compute() {
    let engine = test_engine();
    let input = json!({});
    assert_eq!(CreateSandboxTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
    assert_eq!(ExecTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
    assert_eq!(WriteFileTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
    assert_eq!(ReadFileTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
    assert_eq!(CheckpointTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
    assert_eq!(ForkTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
    assert_eq!(SleepTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
    assert_eq!(WakeTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
    assert_eq!(DestroyTool::new(Arc::clone(&engine)).off_box(&input), OffBox::CloudCompute);
}

#[test]
fn test_all_tools_audit_kind_sandbox() {
    let engine = test_engine();
    assert_eq!(CreateSandboxTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
    assert_eq!(ExecTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
    assert_eq!(WriteFileTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
    assert_eq!(ReadFileTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
    assert_eq!(CheckpointTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
    assert_eq!(ForkTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
    assert_eq!(SleepTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
    assert_eq!(WakeTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
    assert_eq!(DestroyTool::new(Arc::clone(&engine)).audit_kind(), AuditToolKind::Sandbox);
}

#[test]
fn test_audit_summary_targets() {
    let engine = test_engine();

    let create = CreateSandboxTool::new(Arc::clone(&engine));
    let summary = create.audit_summary(&json!({"name": "my-vm"}));
    assert!(summary.is_some());
    let s = summary.unwrap();
    assert_eq!(s.targets, vec!["my-vm".to_string()]);
    assert!(s.summary.unwrap().contains("my-vm"));

    let exec = ExecTool::new(Arc::clone(&engine));
    let summary = exec.audit_summary(&json!({"sandbox_id": "vm1", "command": "ls"}));
    assert!(summary.is_some());
    let s = summary.unwrap();
    assert_eq!(s.targets, vec!["vm1".to_string()]);
}

#[test]
fn test_audit_summary_missing_fields() {
    let engine = test_engine();
    let create = CreateSandboxTool::new(Arc::clone(&engine));
    assert!(create.audit_summary(&json!({})).is_none());

    let exec = ExecTool::new(Arc::clone(&engine));
    assert!(exec.audit_summary(&json!({"sandbox_id": "vm1"})).is_none());
}

// ---- ChronoVmToolset registration & export ----

#[test]
fn test_toolset_registration() {
    let toolset = ChronoVmToolset::new(test_engine());
    assert!(toolset.get("chronovm_create_sandbox").is_some());
    assert!(toolset.get("chronovm_exec").is_some());
    assert!(toolset.get("chronovm_write_file").is_some());
    assert!(toolset.get("chronovm_read_file").is_some());
    assert!(toolset.get("chronovm_checkpoint").is_some());
    assert!(toolset.get("chronovm_fork").is_some());
    assert!(toolset.get("chronovm_sleep").is_some());
    assert!(toolset.get("chronovm_wake").is_some());
    assert!(toolset.get("chronovm_destroy").is_some());
    assert!(toolset.get("nonexistent").is_none());
}

#[test]
fn test_toolset_tool_defs_export() {
    let toolset = ChronoVmToolset::new(test_engine());
    let defs = toolset.tool_defs();
    assert_eq!(defs.len(), 9);

    // Should be sorted by name
    for i in 0..defs.len() - 1 {
        assert!(defs[i].name <= defs[i + 1].name);
    }

    // Each def should have name, description, input_schema
    for def in &defs {
        assert!(!def.name.is_empty());
        assert!(!def.description.is_empty());
        assert!(def.input_schema.get("type").is_some());
    }
}

#[test]
fn test_toolset_shared_engine() {
    let engine = test_engine();
    let toolset1 = ChronoVmToolset::new(Arc::clone(&engine));
    let toolset2 = ChronoVmToolset::new(Arc::clone(&engine));

    // Both toolsets should reference the same underlying engine
    assert!(Arc::ptr_eq(toolset1.engine(), toolset2.engine()));
}

#[test]
fn test_all_tool_names() {
    let names = thclaws_chronovm_tool::all_tool_names();
    assert_eq!(names.len(), 9);
    assert!(names.contains(&"chronovm_create_sandbox"));
    assert!(names.contains(&"chronovm_exec"));
    assert!(names.contains(&"chronovm_destroy"));
}

// ---- Error handling ----

#[test]
fn test_error_kind_classification() {
    assert_eq!(Error::Invalid("test".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("test".into()).kind(), ErrorKind::Invalid);

    assert_eq!(Error::Denied("test".into()).kind(), ErrorKind::Denied);

    assert_eq!(Error::Unavailable("test".into()).kind(), ErrorKind::Unavailable);

    assert_eq!(Error::Terminated("test".into()).kind(), ErrorKind::Terminated);

    assert_eq!(Error::Process("test".into()).kind(), ErrorKind::Failed);
    assert_eq!(
        Error::Remote {
            operation: "test",
            message: "test".into()
        }
        .kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Decode {
            operation: "test",
            message: "test".into()
        }
        .kind(),
        ErrorKind::Failed
    );

    assert_eq!(Error::Timeout("test".into()).kind(), ErrorKind::Timeout);
}

#[test]
fn test_error_display() {
    let e = Error::Invalid("test message".into());
    assert_eq!(e.to_string(), "invalid: test message");

    let e = Error::MissingApiKey;
    assert!(e.to_string().contains("CHRONOVM_API_KEY"));

    let e = Error::Remote {
        operation: "create sandbox",
        message: "HTTP 500".into(),
    };
    assert!(e.to_string().contains("create sandbox"));
    assert!(e.to_string().contains("HTTP 500"));
}

#[test]
fn test_error_into_string() {
    let e = Error::Process("command failed".into());
    assert_eq!(e.into_string(), "process failed: command failed");
}

// ---- Config tests ----

#[test]
fn test_chrono_vm_config_new() {
    let cfg = ChronoVmConfig::new("https://example.com", "test-key");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.api_key, "test-key");
    assert_eq!(cfg.template, "coding-agent");
    assert_eq!(cfg.vcpus, 2);
    assert_eq!(cfg.mem_mib, 2048);
    assert_eq!(cfg.workspace_dir, "/workspace");
}

#[test]
fn test_chrono_vm_config_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://example.com/", "test-key");
    assert_eq!(cfg.base_url, "https://example.com");
}

#[test]
fn test_chrono_vm_config_from_lookup() {
    // Environment variable may or may not be set, so just test the API
    let result = ChronoVmConfig::from_lookup("CHRONOVM_TEST_VAR_NONEXISTENT");
    assert!(result.is_none());
}

// ---- ExecResponse normalization ----

#[test]
fn test_exec_response_daemon_clean_stdout() {
    let resp: client::ExecResponse = serde_json::from_value(json!({
        "daemon": {
            "clean_stdout": "output from daemon",
            "exit_code": 0
        }
    }))
    .expect("parse");

    assert_eq!(resp.raw_stdout(), "output from daemon");
    assert_eq!(resp.daemon_exit_code(), 0);

    let outcome = resp.into_outcome();
    assert!(outcome.stdout.contains("output from daemon"));
    assert!(outcome.is_success());
}

#[test]
fn test_exec_response_top_level_stdout() {
    let resp: client::ExecResponse = serde_json::from_value(json!({
        "stdout": "top level output",
        "exit_code": 42
    }))
    .expect("parse");

    assert_eq!(resp.raw_stdout(), "top level output");
    assert_eq!(resp.daemon_exit_code(), 42);
}

#[test]
fn test_exec_response_daemon_precedence() {
    // daemon.clean_stdout should win over top-level stdout
    let resp: client::ExecResponse = serde_json::from_value(json!({
        "stdout": "top level",
        "daemon": {
            "clean_stdout": "daemon clean",
            "stdout": "daemon raw",
            "exit_code": 0
        }
    }))
    .expect("parse");

    assert_eq!(resp.raw_stdout(), "daemon clean");
}

#[test]
fn test_exec_response_sentinel_extraction() {
    let resp: client::ExecResponse = serde_json::from_value(json!({
        "daemon": {
            "clean_stdout": "output\n__THCLAWS_CVM_EXIT__:7\n",
            "exit_code": 0
        }
    }))
    .expect("parse");

    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 7);
    assert_eq!(outcome.stdout, "output\n");
}

// ---- Tool call validation (sync tests for missing fields) ----

#[test]
fn test_fork_audit_summary_default_name() {
    let tool = ForkTool::new(test_engine());
    // When name is missing, defaults to ckpt_id
    let summary = tool.audit_summary(&json!({"ckpt_id": "ckpt-123"}));
    assert!(summary.is_some());
    let s = summary.unwrap();
    assert_eq!(s.targets, vec!["ckpt-123".to_string()]);
    assert!(s.summary.unwrap().contains("ckpt-123"));
}

#[test]
fn test_write_file_approval_summary_decodes_base64() {
    let tool = WriteFileTool::new(test_engine());
    let content = b"hello world";
    let b64 = client::encode_base64(content);
    let summary = tool.approval_summary(&json!({
        "sandbox_id": "vm1",
        "path": "/test.txt",
        "content_b64": b64
    }));
    assert!(summary.is_some());
    let s = summary.unwrap();
    assert!(s.contains("11 bytes"));
    assert!(s.contains("/test.txt"));
}

#[test]
fn test_destroy_tool_requires_approval() {
    let tool = DestroyTool::new(test_engine());
    assert!(tool.requires_approval(&json!({"sandbox_id": "vm1"})));
}

#[test]
fn test_sleep_wake_approval_summaries() {
    let sleep = SleepTool::new(test_engine());
    let summary = sleep.approval_summary(&json!({"sandbox_id": "vm1"}));
    assert!(summary.is_some());
    assert!(summary.unwrap().contains("vm1"));

    let wake = WakeTool::new(test_engine());
    let summary = wake.approval_summary(&json!({"sandbox_id": "vm2"}));
    assert!(summary.is_some());
    assert!(summary.unwrap().contains("vm2"));
}

#[test]
fn test_checkpoint_approval_summary() {
    let tool = CheckpointTool::new(test_engine());
    let summary = tool.approval_summary(&json!({"sandbox_id": "vm1"}));
    assert!(summary.is_some());
    assert!(summary.unwrap().contains("vm1"));
}

// ---- Status mapping ----

#[test]
fn test_map_status_error_401() {
    let err = client::map_status_error(
        reqwest::StatusCode::UNAUTHORIZED,
        "unauthorized",
        "test",
    );
    assert!(matches!(err, Error::Denied(_)));
}

#[test]
fn test_map_status_error_404() {
    let err = client::map_status_error(reqwest::StatusCode::NOT_FOUND, "not found", "test");
    assert!(matches!(err, Error::Unavailable(_)));
}

#[test]
fn test_map_status_error_409() {
    let err = client::map_status_error(reqwest::StatusCode::CONFLICT, "conflict", "test");
    assert!(matches!(err, Error::Invalid(_)));
}

#[test]
fn test_map_status_error_410() {
    let err = client::map_status_error(reqwest::StatusCode::GONE, "gone", "test");
    assert!(matches!(err, Error::Terminated(_)));
}

#[test]
fn test_map_status_error_500() {
    let err = client::map_status_error(
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "server error",
        "test",
    );
    assert!(matches!(err, Error::Remote { .. }));
}

// ---- AuditSummary struct ----

#[test]
fn test_audit_summary_serialization() {
    let summary = AuditSummary {
        targets: vec!["vm1".to_string(), "vm2".to_string()],
        summary: Some("test operation".to_string()),
    };

    let json = serde_json::to_value(&summary).expect("serialize");
    assert_eq!(json["targets"], json!(["vm1", "vm2"]));
    assert_eq!(json["summary"], "test operation");
}

// ---- Tool trait object safety ----

#[test]
fn test_tool_trait_object_safety() {
    let engine = test_engine();
    let tool: Arc<dyn Tool> = Arc::new(CreateSandboxTool::new(engine));
    assert_eq!(tool.name(), "chronovm_create_sandbox");
    assert!(!tool.description().is_empty());
    assert!(tool.input_schema().is_object());
}