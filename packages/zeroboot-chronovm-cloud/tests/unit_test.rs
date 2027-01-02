use zeroboot_chronovm_cloud::{
    build_command_with_timeout, build_env_exports, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, ChronoVmEngine, ChronoVmZerobootCloud, CowBranchResult, CowForkBatch,
    CreateSandboxRequest, DaemonExec, Error, ErrorKind, ExecOutcome, ExecResponse,
        OverflowDecision, OverflowPolicy, OverflowReason, ZerobootInstance,
    ZerobootInstanceState, ZerobootVmSpec, DEFAULT_BASE_URL, EXIT_SENTINEL_PREFIX,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn provider() -> ChronoVmZerobootCloud {
    ChronoVmZerobootCloud::new(engine())
}

fn sample_spec() -> ZerobootVmSpec {
    ZerobootVmSpec {
        name: "test-vm".to_string(),
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        cwd: "/workspace".to_string(),
        env: std::collections::HashMap::new(),
    }
}

fn sample_policy() -> OverflowPolicy {
    OverflowPolicy::default()
}

// ---------------------------------------------------------------------------
// ZerobootVmSpec tests
// ---------------------------------------------------------------------------

#[test]
fn vm_spec_lightweight_defaults() {
    let spec = ZerobootVmSpec::lightweight("test-agent", "coding-agent");
    assert_eq!(spec.name, "test-agent");
    assert_eq!(spec.template, "coding-agent");
    assert_eq!(spec.vcpus, 1);
    assert_eq!(spec.mem_mib, 512);
    assert_eq!(spec.cwd, "/workspace");
    assert!(spec.env.is_empty());
}

#[test]
fn vm_spec_validate_ok() {
    let spec = sample_spec();
    assert!(spec.validate().is_ok());
}

#[test]
fn vm_spec_validate_empty_name() {
    let mut spec = sample_spec();
    spec.name = "".to_string();
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn vm_spec_validate_empty_template() {
    let mut spec = sample_spec();
    spec.template = "".to_string();
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn vm_spec_validate_zero_vcpus() {
    let mut spec = sample_spec();
    spec.vcpus = 0;
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn vm_spec_validate_zero_mem() {
    let mut spec = sample_spec();
    spec.mem_mib = 0;
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn vm_spec_validate_empty_cwd() {
    let mut spec = sample_spec();
    spec.cwd = "".to_string();
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn vm_spec_serde_roundtrip() {
    let spec = sample_spec();
    let json = serde_json::to_string(&spec).expect("json");
    let parsed: ZerobootVmSpec = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, spec);
}

#[test]
fn vm_spec_with_env() {
    let spec = sample_spec().with_env("FOO", "bar");
    assert_eq!(spec.env.get("FOO"), Some(&"bar".to_string()));
}

// ---------------------------------------------------------------------------
// OverflowDecision tests
// ---------------------------------------------------------------------------

#[test]
fn overflow_decision_is_cloud_variants() {
    assert!(OverflowDecision::ChronoVmCloudBurst.is_cloud());
    assert!(!OverflowDecision::LocalZeroboot.is_cloud());
}

#[test]
fn overflow_decision_as_str_covers_all_variants() {
    assert_eq!(OverflowDecision::LocalZeroboot.as_str(), "local_zeroboot");
    assert_eq!(OverflowDecision::ChronoVmCloudBurst.as_str(), "chronovm_cloud_burst");
}

#[test]
fn overflow_decision_serde_roundtrip() {
    let dec = OverflowDecision::ChronoVmCloudBurst;
    let json = serde_json::to_string(&dec).expect("json");
    assert_eq!(json, "\"chronovm_cloud_burst\"");
    let parsed: OverflowDecision = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, dec);
}

// ---------------------------------------------------------------------------
// OverflowReason tests
// ---------------------------------------------------------------------------

#[test]
fn overflow_reason_as_str_covers_all_variants() {
    assert_eq!(OverflowReason::VcpuCapacityExceeded.as_str(), "vcpu_capacity_exceeded");
    assert_eq!(OverflowReason::MemCapacityExceeded.as_str(), "mem_capacity_exceeded");
    assert_eq!(OverflowReason::SwarmFanoutExceeded.as_str(), "swarm_fanout_exceeded");
    assert_eq!(OverflowReason::BurstModeRequested.as_str(), "burst_mode_requested");
    assert_eq!(OverflowReason::CloudOnlyOverride.as_str(), "cloud_only_override");
    assert_eq!(OverflowReason::StaysLocal.as_str(), "stays_local");
}

#[test]
fn overflow_reason_serde_roundtrip() {
    let reason = OverflowReason::BurstModeRequested;
    let json = serde_json::to_string(&reason).expect("json");
    assert_eq!(json, "\"burst_mode_requested\"");
    let parsed: OverflowReason = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, reason);
}

// ---------------------------------------------------------------------------
// OverflowPolicy tests
// ---------------------------------------------------------------------------

#[test]
fn overflow_policy_default_never_offloads_small() {
    let policy = sample_policy();
    let spec = sample_spec();
    let result = policy.decide(&spec, false, false, None);
    assert!(!result.should_overflow());
    assert_eq!(result.decision, OverflowDecision::LocalZeroboot);
}

#[test]
fn overflow_policy_never_overflow() {
    let policy = OverflowPolicy::never_overflow();
    let spec = sample_spec();
    let result = policy.decide(&spec, true, true, Some(100));
    assert!(!result.should_overflow());
}

#[test]
fn overflow_policy_always_overflow() {
    let policy = OverflowPolicy::always_overflow();
    let spec = ZerobootVmSpec::lightweight("test", "tmpl");
    // Always-offload enables burst_mode and cloud_only, so even a tiny spec overflows.
    let result = policy.decide(&spec, true, true, None);
    assert!(result.should_overflow());
    let result = policy.decide(&spec, false, false, None);
    // Without burst/cloud flags and zero ceilings, tiny specs stay local.
    assert!(!result.should_overflow());
}

#[test]
fn overflow_policy_offload_burst_mode() {
    let policy = sample_policy();
    let spec = sample_spec();
    let result = policy.decide(&spec, true, false, None);
    assert!(result.should_overflow());
    assert_eq!(result.reason, OverflowReason::BurstModeRequested);
}

#[test]
fn overflow_policy_offload_cloud_only() {
    let policy = sample_policy();
    let spec = sample_spec();
    let result = policy.decide(&spec, false, true, None);
    assert!(result.should_overflow());
    assert_eq!(result.reason, OverflowReason::CloudOnlyOverride);
}

#[test]
fn overflow_policy_offload_vcpu_ceiling() {
    let policy = sample_policy();
    let spec = ZerobootVmSpec {
        vcpus: 16,
        ..sample_spec()
    };
    let result = policy.decide(&spec, false, false, None);
    assert!(result.should_overflow());
    assert_eq!(result.reason, OverflowReason::VcpuCapacityExceeded);
}

#[test]
fn overflow_policy_offload_mem_ceiling() {
    let policy = sample_policy();
    let spec = ZerobootVmSpec {
        mem_mib: 16384,
        ..sample_spec()
    };
    let result = policy.decide(&spec, false, false, None);
    assert!(result.should_overflow());
    assert_eq!(result.reason, OverflowReason::MemCapacityExceeded);
}

#[test]
fn overflow_policy_offload_swarm_fanout() {
    let policy = sample_policy();
    let spec = sample_spec();
    let result = policy.decide(&spec, false, false, Some(16));
    assert!(result.should_overflow());
    assert_eq!(result.reason, OverflowReason::SwarmFanoutExceeded);
}

#[test]
fn overflow_decision_result_should_overflow() {
    let policy = sample_policy();
    let spec = sample_spec();
    let result = policy.decide(&spec, true, false, None);
    assert!(result.should_overflow());
}

// ---------------------------------------------------------------------------
// CowForkBatch tests
// ---------------------------------------------------------------------------

#[test]
fn cow_fork_batch_new() {
    let batch = CowForkBatch::new(
        "ckpt-123",
        vec!["clone-1".to_string(), "clone-2".to_string()],
        2,
        2048,
    );
    assert_eq!(batch.checkpoint_id, "ckpt-123");
    assert_eq!(batch.fork_names.len(), 2);
    assert_eq!(batch.vcpus, 2);
    assert_eq!(batch.mem_mib, 2048);
}

#[test]
fn cow_fork_batch_validate_ok() {
    let batch = CowForkBatch::new("ckpt", vec!["clone".to_string()], 1, 512);
    assert!(batch.validate().is_ok());
}

#[test]
fn cow_fork_batch_validate_empty_checkpoint() {
    let mut batch = CowForkBatch::new("ckpt", vec!["clone".to_string()], 1, 512);
    batch.checkpoint_id = "".to_string();
    assert!(matches!(batch.validate(), Err(Error::Invalid(_))));
}

#[test]
fn cow_fork_batch_validate_empty_names() {
    let batch = CowForkBatch::new("ckpt", vec![], 1, 512);
    assert!(matches!(batch.validate(), Err(Error::Invalid(_))));
}

#[test]
fn cow_fork_batch_validate_zero_vcpus() {
    let batch = CowForkBatch::new("ckpt", vec!["clone".to_string()], 0, 512);
    assert!(matches!(batch.validate(), Err(Error::Invalid(_))));
}

#[test]
fn cow_fork_batch_serde_roundtrip() {
    let batch = CowForkBatch::new("ckpt", vec!["c1".to_string()], 2, 2048);
    let json = serde_json::to_string(&batch).expect("json");
    let parsed: CowForkBatch = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, batch);
}

// ---------------------------------------------------------------------------
// CowBranchResult tests
// ---------------------------------------------------------------------------

#[test]
fn cow_branch_result_ok() {
    let res = CowBranchResult::ok("clone-1", "sbx-123");
    assert_eq!(res.name, "clone-1");
    assert_eq!(res.sandbox_id, "sbx-123");
    assert!(res.success);
    assert!(res.error.is_none());
}

#[test]
fn cow_branch_result_err() {
    let res = CowBranchResult::err("clone-1", "fork failed");
    assert_eq!(res.name, "clone-1");
    assert!(res.sandbox_id.is_empty());
    assert!(!res.success);
    assert_eq!(res.error, Some("fork failed".to_string()));
}

#[test]
fn cow_branch_result_serde_roundtrip() {
    let res = CowBranchResult::ok("test", "sbx-1");
    let json = serde_json::to_string(&res).expect("json");
    let parsed: CowBranchResult = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, res);
}

// ---------------------------------------------------------------------------
// ZerobootInstanceState tests
// ---------------------------------------------------------------------------

#[test]
fn instance_state_as_str_covers_all_variants() {
    assert_eq!(ZerobootInstanceState::Ready.as_str(), "ready");
    assert_eq!(ZerobootInstanceState::Frozen.as_str(), "frozen");
    assert_eq!(ZerobootInstanceState::Terminated.as_str(), "terminated");
}

#[test]
fn instance_state_serde_roundtrip() {
    let state = ZerobootInstanceState::Frozen;
    let json = serde_json::to_string(&state).expect("json");
    assert_eq!(json, "\"frozen\"");
    let parsed: ZerobootInstanceState = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, state);
}

// ---------------------------------------------------------------------------
// ZerobootInstance tests
// ---------------------------------------------------------------------------

#[test]
fn zeroboot_instance_is_ready() {
    let inst = ZerobootInstance {
        instance_id: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: "coding-agent".to_string(),
        state: ZerobootInstanceState::Ready,
    };
    assert!(inst.is_ready());
    assert!(!inst.is_frozen());
}

#[test]
fn zeroboot_instance_is_frozen() {
    let inst = ZerobootInstance {
        instance_id: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: "coding-agent".to_string(),
        state: ZerobootInstanceState::Frozen,
    };
    assert!(!inst.is_ready());
    assert!(inst.is_frozen());
}

#[test]
fn zeroboot_instance_serde_roundtrip() {
    let inst = ZerobootInstance {
        instance_id: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: "coding-agent".to_string(),
        state: ZerobootInstanceState::Ready,
    };
    let json = serde_json::to_string(&inst).expect("json");
    let parsed: ZerobootInstance = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, inst);
}

// ---------------------------------------------------------------------------
// Config tests
// ---------------------------------------------------------------------------

#[test]
fn chrono_config_new_trims_trailing_slashes() {
    let cfg = ChronoVmConfig::new("https://example.com///", "k");
    assert_eq!(cfg.base_url, "https://example.com");
}

#[test]
fn chrono_config_with_template() {
    let cfg = cfg().with_template("custom-template");
    assert_eq!(cfg.template, "custom-template");
}

#[test]
fn chrono_config_with_vcpus() {
    let cfg = cfg().with_vcpus(4);
    assert_eq!(cfg.vcpus, 4);
}

#[test]
fn chrono_config_with_mem_mib() {
    let cfg = cfg().with_mem_mib(4096);
    assert_eq!(cfg.mem_mib, 4096);
}

#[test]
fn chrono_config_with_workspace_dir() {
    let cfg = cfg().with_workspace_dir("/custom/workspace");
    assert_eq!(cfg.workspace_dir, "/custom/workspace");
}

// ---------------------------------------------------------------------------
// Shell quoting tests
// ---------------------------------------------------------------------------

#[test]
fn shell_quote_basic() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn shell_quote_with_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

// ---------------------------------------------------------------------------
// Env exports tests
// ---------------------------------------------------------------------------

#[test]
fn build_env_exports_basic() {
    let mut env = std::collections::HashMap::new();
    env.insert("FOO".to_string(), "bar".to_string());
    let exports = build_env_exports(&env);
    assert!(exports.contains("export 'FOO'='bar'"));
}

#[test]
fn build_env_exports_empty() {
    let env = std::collections::HashMap::new();
    let exports = build_env_exports(&env);
    assert!(exports.is_empty());
}

#[test]
fn build_env_exports_multiple_sorted() {
    let mut env = std::collections::HashMap::new();
    env.insert("Z".to_string(), "z".to_string());
    env.insert("A".to_string(), "a".to_string());
    let exports = build_env_exports(&env);
    let lines: Vec<&str> = exports.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("'A'"));
    assert!(lines[1].contains("'Z'"));
}

// ---------------------------------------------------------------------------
// Build command tests
// ---------------------------------------------------------------------------

#[test]
fn build_command_with_timeout_no_cwd() {
    let cmd = build_command_with_timeout("echo test", None, None, Some(30));
    assert!(cmd.contains("timeout 30"));
    assert!(cmd.contains("echo test"));
}

#[test]
fn build_command_with_timeout_no_timeout() {
    let cmd = build_command_with_timeout("echo test", None, None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn build_command_with_timeout_with_cwd() {
    let cmd = build_command_with_timeout("echo test", Some("/workspace"), None, None);
    assert!(cmd.contains("cd '/workspace'"));
}

#[test]
fn build_command_with_env() {
    let mut env = std::collections::HashMap::new();
    env.insert("FOO".to_string(), "bar".to_string());
    let cmd = build_command_with_timeout("echo $FOO", None, Some(&env), None);
    assert!(cmd.contains("export 'FOO'='bar'"));
    assert!(cmd.contains("echo $FOO"));
}

#[test]
fn build_wrapped_command_includes_sentinel() {
    let cmd = build_wrapped_command("echo test");
    assert!(cmd.contains(EXIT_SENTINEL_PREFIX));
    assert!(cmd.contains("echo test"));
}

#[test]
fn build_write_file_script_includes_base64() {
    let script = build_write_file_script("/workspace/test.txt", "SGVsbG8=");
    assert!(script.contains("base64 -d"));
    assert!(script.contains("SGVsbG8="));
}

#[test]
fn build_read_file_script_includes_path() {
    let script = build_read_file_script("/workspace/test.txt");
    assert!(script.contains("base64"));
    assert!(script.contains("/workspace/test.txt"));
}

#[test]
fn build_mkdir_script_includes_path() {
    let script = build_mkdir_script("/workspace");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("/workspace"));
}

// ---------------------------------------------------------------------------
// Base64 encoding/decoding tests
// ---------------------------------------------------------------------------

#[test]
fn encode_decode_base64_roundtrip() {
    let data = b"hello world";
    let encoded = encode_base64(data);
    let decoded = decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, data);
}

#[test]
fn decode_base64_with_whitespace() {
    let encoded = "SGVsbG8g\nV29ybGQ=";
    let decoded = decode_base64_lenient(encoded).expect("decode");
    assert_eq!(decoded, b"Hello World");
}

#[test]
fn decode_base64_empty_string() {
    let decoded = decode_base64_lenient("").expect("decode");
    assert_eq!(decoded, Vec::<u8>::new());
}

// ---------------------------------------------------------------------------
// Exit code extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_exit_code_with_sentinel() {
    let raw = "output\n__ZEROBOOT_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert!(clean.contains("output"));
    assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
}

#[test]
fn extract_exit_code_with_cmd_done() {
    let raw = "output\n__CMD_DONE__:42\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 42);
    assert!(clean.contains("output"));
}

#[test]
fn extract_exit_code_no_sentinel() {
    let raw = "output\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0); // default
    assert!(clean.contains("output"));
}

// ---------------------------------------------------------------------------
// ExecOutcome tests
// ---------------------------------------------------------------------------

#[test]
fn exec_outcome_is_success() {
    let out = ExecOutcome {
        stdout: "test\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(out.is_success());
}

#[test]
fn exec_outcome_not_success() {
    let out = ExecOutcome {
        stdout: String::new(),
        stderr: "error\n".to_string(),
        exit_code: 1,
    };
    assert!(!out.is_success());
}

// ---------------------------------------------------------------------------
// Error mapping tests
// ---------------------------------------------------------------------------

#[test]
fn map_status_error_401_denied() {
    let status = reqwest::StatusCode::UNAUTHORIZED;
    let err = map_status_error(status, "unauthorized", "test");
    assert!(matches!(err, Error::Denied(_)));
}

#[test]
fn map_status_error_404_unavailable() {
    let status = reqwest::StatusCode::NOT_FOUND;
    let err = map_status_error(status, "not found", "test");
    assert!(matches!(err, Error::Unavailable(_)));
}

#[test]
fn map_status_error_409_invalid() {
    let status = reqwest::StatusCode::CONFLICT;
    let err = map_status_error(status, "conflict", "test");
    assert!(matches!(err, Error::Invalid(_)));
}

#[test]
fn map_status_error_429_unavailable() {
    let status = reqwest::StatusCode::TOO_MANY_REQUESTS;
    let err = map_status_error(status, "rate limit", "test");
    assert!(matches!(err, Error::Unavailable(_)));
}

#[test]
fn map_status_error_500_http() {
    let status = reqwest::StatusCode::INTERNAL_SERVER_ERROR;
    let err = map_status_error(status, "server error", "test");
    assert!(matches!(err, Error::Http { .. }));
}

#[test]
fn error_kind_classification() {
    let err = Error::Invalid("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Invalid);
    
    let err = Error::Denied("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Denied);
    
    let err = Error::Timeout("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Timeout);
    
    let err = Error::Overflow("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Overflow);
}

// ---------------------------------------------------------------------------
// Checkpoint extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_checkpoint_id_from_daemon() {
    let json = serde_json::json!({
        "daemon": {
            "ckpt_id": "ckpt-123"
        }
    });
    let id = extract_checkpoint_id(&json);
    assert_eq!(id, Some("ckpt-123".to_string()));
}

#[test]
fn extract_checkpoint_id_from_top_level() {
    let json = serde_json::json!({
        "checkpoint_id": "ckpt-456"
    });
    let id = extract_checkpoint_id(&json);
    assert_eq!(id, Some("ckpt-456".to_string()));
}

#[test]
fn extract_checkpoint_id_missing() {
    let json = serde_json::json!({});
    let id = extract_checkpoint_id(&json);
    assert_eq!(id, None);
}

// ---------------------------------------------------------------------------
// Timeout detection tests
// ---------------------------------------------------------------------------

#[test]
fn is_timeout_exit_detects_124() {
    assert!(is_timeout_exit(124));
}

#[test]
fn is_timeout_exit_detects_137() {
    assert!(is_timeout_exit(137));
}

#[test]
fn is_timeout_exit_rejects_others() {
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
    assert!(!is_timeout_exit(255));
}

// ---------------------------------------------------------------------------
// Engine basic tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn engine_new_succeeds() {
    let engine = engine();
    assert!(!engine.config().api_key.is_empty());
}

#[tokio::test]
async fn engine_from_api_key_succeeds() {
    let engine = ChronoVmEngine::from_api_key("test-key").expect("engine");
    assert_eq!(engine.config().base_url, DEFAULT_BASE_URL);
}

#[tokio::test]
async fn engine_register_and_resolve() {
    let engine = engine();
    engine.register_sandbox("test-instance", "sbx-123".to_string()).await;
    let resolved = engine.resolve_sandbox_id("test-instance").await;
    assert_eq!(resolved, "sbx-123");
}

#[tokio::test]
async fn engine_resolve_fallback_to_name() {
    let engine = engine();
    let resolved = engine.resolve_sandbox_id("unknown").await;
    assert_eq!(resolved, "unknown");
}

#[tokio::test]
async fn engine_unregister_take() {
    let engine = engine();
    engine.register_sandbox("test", "sbx-1".to_string()).await;
    let id = engine.unregister_take_sandbox("test").await;
    assert_eq!(id, Some("sbx-1".to_string()));
}

#[tokio::test]
async fn engine_tracked_count() {
    let engine = engine();
    engine.register_sandbox("a", "sbx-1".to_string()).await;
    engine.register_sandbox("b", "sbx-2".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
}

#[tokio::test]
async fn engine_tracked_names_sorted() {
    let engine = engine();
    engine.register_sandbox("z", "sbx-1".to_string()).await;
    engine.register_sandbox("a", "sbx-2".to_string()).await;
    let names = engine.tracked_sandbox_names().await;
    assert_eq!(names, vec!["a", "z"]);
}

// ---------------------------------------------------------------------------
// Provider basic tests (offline)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn provider_new_succeeds() {
    let prov = provider();
    assert!(prov.engine().config().api_key == "k");
}

#[tokio::test]
async fn provider_from_api_key_succeeds() {
    let prov = ChronoVmZerobootCloud::from_api_key("test-key").expect("provider");
    assert_eq!(prov.engine().config().base_url, DEFAULT_BASE_URL);
}

#[tokio::test]
async fn provider_arc_succeeds() {
    let prov = ChronoVmZerobootCloud::arc(engine());
    let _ = prov.engine();
}

// ---------------------------------------------------------------------------
// CreateSandboxRequest tests
// ---------------------------------------------------------------------------

#[test]
fn create_sandbox_request_serialization() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_string(&req).expect("json");
    assert!(json.contains("coding-agent"));
    assert!(json.contains("\"vcpus\":2"));
    assert!(json.contains("\"mem_mib\":2048"));
}

// ---------------------------------------------------------------------------
// DaemonExec tests
// ---------------------------------------------------------------------------

#[test]
fn daemon_exec_structure() {
    let de = DaemonExec {
        clean_stdout: Some("clean output".to_string()),
        stdout: Some("raw output".to_string()),
        stderr: Some("error".to_string()),
        exit_code: Some(0),
    };
    assert_eq!(de.clean_stdout, Some("clean output".to_string()));
    assert_eq!(de.exit_code, Some(0));
}

// ---------------------------------------------------------------------------
// ExecResponse resolution tests
// ---------------------------------------------------------------------------

#[test]
fn exec_response_raw_stdout_from_daemon() {
    let json = r#"{
        "daemon": {
            "clean_stdout": "clean",
            "stdout": "raw",
            "stderr": "err",
            "exit_code": 0
        }
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    assert_eq!(resp.raw_stdout(), "clean");
    assert_eq!(resp.raw_stderr(), "err");
    assert_eq!(resp.daemon_exit_code(), 0);
}

#[test]
fn exec_response_raw_stdout_fallback() {
    let json = r#"{
        "stdout": "top-level",
        "stderr": "err",
        "exit_code": 1
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    assert_eq!(resp.raw_stdout(), "top-level");
    assert_eq!(resp.daemon_exit_code(), 1);
}

#[test]
fn exec_response_into_outcome_with_sentinel() {
    let json = r#"{
        "stdout": "output\n__ZEROBOOT_CVM_EXIT__:42\n",
        "stderr": "",
        "exit_code": 0
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 42);
    assert!(outcome.stdout.contains("output"));
}