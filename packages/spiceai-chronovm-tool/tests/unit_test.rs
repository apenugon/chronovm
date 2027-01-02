//! Integration tests for the Spice.ai ChronoVM tool seam.
//!
//! These tests run entirely offline with no API key required, covering
//! config construction, shell helpers, base64 round-trips, wire payload
//! serialization, sentinel/exit-code extraction, error taxonomy, tool
//! metadata, argument parsing, and catalog assembly.

use std::sync::Arc;

use spiceai_chronovm_tool::{
    client::{
        build_command_with_timeout, build_mkdir_script, build_read_file_script,
        build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
        extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
        shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
        ExecRequestPayload, ExecResponse, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
        DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
    },
    contract::{chronovm_tool_catalog_name, SpiceToolCatalog, ToolAccess},
    engine::ChronoVmEngine,
    error::{Error, ErrorKind},
    tools::ToolResult,
    ChronoVmToolCatalog, CHRONOVM_TOOL_NAMES, CHRONOVM_TOOL_CATALOG_NAME,
};

fn test_engine() -> Arc<ChronoVmEngine> {
    Arc::new(
        ChronoVmEngine::from_api_key("test-key")
            .expect("engine construction"),
    )
}

fn test_catalog() -> ChronoVmToolCatalog {
    ChronoVmToolCatalog::from_api_key("test-key").expect("catalog construction")
}

// ---- Config tests ----

#[test]
fn test_config_new_sets_defaults() {
    let cfg = ChronoVmConfig::new("https://example.com", "test-key");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.api_key, "test-key");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(cfg.workspace_dir, DEFAULT_WORKSPACE_DIR);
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
        .with_mem_mib(4096)
        .with_workspace_dir("/work");
    assert_eq!(cfg.template, "my-template");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workspace_dir, "/work");
}

#[test]
fn test_config_from_lookup_missing() {
    assert!(ChronoVmConfig::from_lookup("NONEXISTENT_VAR_SPICE_TEST_12345").is_none());
}

#[test]
fn test_config_from_env_missing_key_is_error() {
    // CHRONOVM_API_KEY may or may not be set; either way from_env must
    // return a typed result. When unset it must be MissingApiKey.
    if std::env::var("CHRONOVM_API_KEY").is_err() {
        assert!(matches!(ChronoVmConfig::from_env(), Err(Error::MissingApiKey)));
    }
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
    // The timeout must wrap in `sh -c`, never exec `cd` directly.
    assert!(cmd.contains("sh -c"));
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
    // CRITICAL: %s must be used, not $__rc literally inside single quotes.
    assert!(cmd.contains("__SPICE_CVM_EXIT__:%s"));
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

#[test]
fn test_build_mkdir_script() {
    let script = build_mkdir_script("/workspace");
    assert!(script.starts_with("mkdir -p "));
    assert!(script.contains("/workspace"));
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
fn test_decode_base64_lenient_strips_all_whitespace() {
    let payload = "aGVs\nbG8=\r";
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
fn test_extract_exit_code_with_spice_sentinel() {
    let (stdout, code) = extract_exit_code("output\n__SPICE_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert!(stdout.contains("output"));
    assert!(!stdout.contains("__SPICE_CVM_EXIT__"));
}

#[test]
fn test_extract_exit_code_spice_takes_precedence() {
    let (stdout, code) = extract_exit_code(
        "output\n__CMD_DONE__:0\n__SPICE_CVM_EXIT__:1\n",
    );
    assert_eq!(code, 1);
    assert!(!stdout.contains("__SPICE_CVM_EXIT__"));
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
    // Ensure NOT vcpu or memory_mb.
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
fn test_create_sandbox_response_missing_all_ids() {
    let json = serde_json::json!({});
    let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.extract_sandbox_id(), None);
}

#[test]
fn test_exec_request_payload_serialization() {
    let payload = ExecRequestPayload {
        command: "echo hello".to_string(),
    };
    let json = serde_json::to_value(&payload).unwrap();
    assert_eq!(json["command"], "echo hello");
    // Ensure NOT cmd.
    assert!(json.get("cmd").is_none());
}

#[test]
fn test_exec_response_prefers_daemon_clean_stdout() {
    let json = serde_json::json!({
        "stdout": "toplevel",
        "daemon": {"clean_stdout": "clean", "stdout": "raw"}
    });
    let resp: ExecResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.raw_stdout(), "clean");
}

#[test]
fn test_exec_response_falls_back_to_daemon_stdout() {
    let json = serde_json::json!({
        "stdout": "toplevel",
        "daemon": {"stdout": "raw"}
    });
    let resp: ExecResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.raw_stdout(), "raw");
}

#[test]
fn test_exec_response_falls_back_to_toplevel_stdout() {
    let json = serde_json::json!({
        "stdout": "toplevel"
    });
    let resp: ExecResponse = serde_json::from_value(json).unwrap();
    assert_eq!(resp.raw_stdout(), "toplevel");
}

#[test]
fn test_exec_response_stderr_and_exit_code() {
    let json = serde_json::json!({
        "stderr": "boom",
        "exit_code": 3,
        "daemon": {"stderr": "daemon-boom", "exit_code": 5}
    });
    let resp: ExecResponse = serde_json::from_value(json).unwrap();
    // daemon fields take precedence.
    assert_eq!(resp.raw_stderr(), "daemon-boom");
    assert_eq!(resp.daemon_exit_code(), 5);
}

#[test]
fn test_exec_response_into_outcome_uses_sentinel() {
    let json = serde_json::json!({
        "daemon": {"clean_stdout": "hello\n__SPICE_CVM_EXIT__:0\n", "exit_code": 0}
    });
    let resp: ExecResponse = serde_json::from_value(json).unwrap();
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert!(out.stdout.contains("hello"));
    assert!(!out.stdout.contains("__SPICE_CVM_EXIT__"));
    assert!(out.is_success());
}

// ---- Checkpoint ID extraction tests ----

#[test]
fn test_extract_checkpoint_id_daemon_first() {
    let json = serde_json::json!({
        "daemon": {"ckpt_id": "ckpt-123"},
        "ckpt_id": "fallback"
    });
    assert_eq!(extract_checkpoint_id(&json), Some("ckpt-123".to_string()));
}

#[test]
fn test_extract_checkpoint_id_fallback_to_toplevel() {
    let json = serde_json::json!({"ckpt_id": "ckpt-456"});
    assert_eq!(extract_checkpoint_id(&json), Some("ckpt-456".to_string()));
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
    assert_eq!(Error::Invalid("test".to_string()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Denied("test".to_string()).kind(), ErrorKind::Denied);
    assert_eq!(
        Error::Unavailable("test".to_string()).kind(),
        ErrorKind::Unavailable
    );
    assert_eq!(Error::Process("test".to_string()).kind(), ErrorKind::Failed);
    assert_eq!(
        Error::Remote {
            operation: "test",
            message: "test".to_string()
        }
        .kind(),
        ErrorKind::Failed
    );
    assert_eq!(Error::Timeout("test".to_string()).kind(), ErrorKind::Timeout);
    assert_eq!(
        Error::Terminated("test".to_string()).kind(),
        ErrorKind::Terminated
    );
}

#[test]
fn test_error_into_string() {
    let e = Error::Invalid("test".to_string());
    let s = e.into_string();
    assert!(s.contains("test"));
}

#[test]
fn test_error_display_missing_key_mentions_env() {
    let e = Error::MissingApiKey;
    let s = e.to_string();
    assert!(s.contains("CHRONOVM_API_KEY"));
}

#[test]
fn test_map_status_error_401() {
    let e = map_status_error(reqwest::StatusCode::from_u16(401).unwrap(), "unauthorized", "test");
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn test_map_status_error_404() {
    let e = map_status_error(reqwest::StatusCode::from_u16(404).unwrap(), "not found", "test");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn test_map_status_error_409() {
    let e = map_status_error(reqwest::StatusCode::from_u16(409).unwrap(), "conflict", "test");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn test_map_status_error_410() {
    let e = map_status_error(reqwest::StatusCode::from_u16(410).unwrap(), "gone", "test");
    assert_eq!(e.kind(), ErrorKind::Terminated);
}

#[test]
fn test_map_status_error_500() {
    let e = map_status_error(reqwest::StatusCode::from_u16(500).unwrap(), "oops", "test");
    assert_eq!(e.kind(), ErrorKind::Failed);
}

#[test]
fn test_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

// ---- Contract / ToolAccess tests ----

#[test]
fn test_tool_access_as_str() {
    assert_eq!(ToolAccess::ReadOnly.as_str(), "read_only");
    assert_eq!(ToolAccess::ReadWrite.as_str(), "read_write");
}

#[test]
fn test_tool_access_display() {
    assert_eq!(ToolAccess::ReadOnly.to_string(), "read_only");
}

#[test]
fn test_catalog_name() {
    assert_eq!(chronovm_tool_catalog_name(), "chronovm");
    assert_eq!(CHRONOVM_TOOL_CATALOG_NAME, "chronovm");
}

// ---- Engine construction tests ----

#[test]
fn test_engine_from_api_key() {
    let engine = ChronoVmEngine::from_api_key("key").unwrap();
    assert_eq!(engine.config().api_key, "key");
    assert_eq!(engine.config().base_url, DEFAULT_BASE_URL);
}

#[test]
fn test_engine_tracked_count_starts_zero() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let engine = test_engine();
    rt.block_on(async {
        assert_eq!(engine.tracked_sandbox_count().await, 0);
        assert!(engine.tracked_sandbox_names().await.is_empty());
    });
}

#[test]
fn test_engine_resolve_unregistered_is_literal() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let engine = test_engine();
    rt.block_on(async {
        // An unregistered name resolves to itself (treated as a raw sandbox id).
        assert_eq!(engine.resolve_sandbox_id_pub("sbx-abc123").await, "sbx-abc123");
    });
}

// ---- Tool metadata tests ----

#[tokio::test]
async fn test_catalog_assembles_nine_tools() {
    let catalog = test_catalog();
    assert_eq!(catalog.name(), "chronovm");
    let tools = catalog.all().await;
    assert_eq!(tools.len(), 9, "catalog must expose exactly 9 tools");
}

#[tokio::test]
async fn test_tool_names_match_constant() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let names: Vec<String> = tools.iter().map(|t| t.name().to_string()).collect();
    assert_eq!(names, CHRONOVM_TOOL_NAMES.to_vec());
}

#[tokio::test]
async fn test_each_tool_has_description_and_parameters() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    for tool in tools {
        assert!(
            tool.description().is_some(),
            "{} must have a description",
            tool.name()
        );
        assert!(
            tool.parameters().is_some(),
            "{} must have a parameters schema",
            tool.name()
        );
    }
}

#[tokio::test]
async fn test_tool_access_levels() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    for tool in tools {
        match tool.name().as_ref() {
            // Read-only: read_file, checkpoint.
            "chronovm_read_file" | "chronovm_checkpoint" => {
                assert_eq!(tool.access(), ToolAccess::ReadOnly, "{} access", tool.name());
            }
            _ => {
                assert_eq!(tool.access(), ToolAccess::ReadWrite, "{} access", tool.name());
            }
        }
    }
}

#[tokio::test]
async fn test_as_any_downcast() {
    let catalog = test_catalog();
    let any = catalog.as_any();
    assert!(any.is::<ChronoVmToolCatalog>());
}

// ---- Tool argument parsing + run tests (offline) ----

#[tokio::test]
async fn test_create_sandbox_missing_name_errors() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let create = tools.iter().find(|t| t.name() == "chronovm_create_sandbox").unwrap();
    let res: ToolResult = create.run("{}").await;
    assert!(res.is_err());
    let err = res.unwrap_err().to_string();
    assert!(err.contains("name"));
}

#[tokio::test]
async fn test_exec_missing_command_errors() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let exec = tools.iter().find(|t| t.name() == "chronovm_exec").unwrap();
    let res: ToolResult = exec.run(r#"{"sandbox":"x"}"#).await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("command"));
}

#[tokio::test]
async fn test_invalid_json_args_error() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let exec = tools.iter().find(|t| t.name() == "chronovm_exec").unwrap();
    let res: ToolResult = exec.run("not json").await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("JSON"));
}

#[tokio::test]
async fn test_non_object_args_error() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let exec = tools.iter().find(|t| t.name() == "chronovm_exec").unwrap();
    let res: ToolResult = exec.run("[1,2,3]").await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("object"));
}

#[tokio::test]
async fn test_write_file_content_coercion_string() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let write = tools.iter().find(|t| t.name() == "chronovm_write_file").unwrap();
    // Missing content should error before any HTTP call.
    let res: ToolResult = write.run(r#"{"sandbox":"x","path":"/tmp/a.txt"}"#).await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("content"));
}

#[tokio::test]
async fn test_fork_missing_checkpoint_errors() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let fork = tools.iter().find(|t| t.name() == "chronovm_fork").unwrap();
    let res: ToolResult = fork.run(r#"{"name":"child"}"#).await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("checkpoint_id"));
}

#[tokio::test]
async fn test_empty_args_defaults_to_empty_object() {
    // Empty args should parse to {} and then fail on the missing required
    // field, NOT on JSON parsing.
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let destroy = tools.iter().find(|t| t.name() == "chronovm_destroy").unwrap();
    let res: ToolResult = destroy.run("").await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("sandbox"));
}

#[tokio::test]
async fn test_read_file_missing_path_errors() {
    let catalog = test_catalog();
    let tools = catalog.all().await;
    let read = tools.iter().find(|t| t.name() == "chronovm_read_file").unwrap();
    let res: ToolResult = read.run(r#"{"sandbox":"x"}"#).await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("path"));
}