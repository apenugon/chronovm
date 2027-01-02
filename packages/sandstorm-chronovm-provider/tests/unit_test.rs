use sandstorm_chronovm_provider::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, ChronoVmEngine, ChronoVmSandstormProvider, CreateSandboxRequest, DaemonExec,
    Error, ErrorKind, ExecOutcome, ExecResponse, FleetPlacement, InstanceDescriptor,
    InstanceState, PlacementReason, PlacementRouter, SandboxQuota,
    SandstormInstance, DEFAULT_BASE_URL, EXIT_SENTINEL_PREFIX,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn provider() -> ChronoVmSandstormProvider {
    ChronoVmSandstormProvider::new(engine())
}

fn sample_quota() -> SandboxQuota {
    SandboxQuota {
        vcpus: 2,
        mem_mib: 2048,
        timeout_secs: 60,
        max_concurrent_forks: 8,
    }
}

fn sample_instance() -> InstanceDescriptor {
    InstanceDescriptor {
        name: "agent-1".to_string(),
        trust_tier: 80,
        requires_isolation: false,
        is_burst_build: false,
        is_browser_task: false,
        min_vcpus: 2,
        min_mem_mib: 2048,
    }
}

// ---------------------------------------------------------------------------
// SandboxQuota tests
// ---------------------------------------------------------------------------

#[test]
fn quota_default_values() {
    let q = SandboxQuota::default();
    assert_eq!(q.vcpus, 2);
    assert_eq!(q.mem_mib, 2048);
    assert_eq!(q.timeout_secs, 60);
    assert_eq!(q.max_concurrent_forks, 8);
}

#[test]
fn quota_validate_ok() {
    let q = sample_quota();
    assert!(q.validate().is_ok());
}

#[test]
fn quota_validate_zero_vcpus() {
    let mut q = sample_quota();
    q.vcpus = 0;
    assert!(matches!(q.validate(), Err(Error::Invalid(_))));
}

#[test]
fn quota_validate_zero_mem() {
    let mut q = sample_quota();
    q.mem_mib = 0;
    assert!(matches!(q.validate(), Err(Error::Invalid(_))));
}

#[test]
fn quota_validate_zero_timeout() {
    let mut q = sample_quota();
    q.timeout_secs = 0;
    assert!(matches!(q.validate(), Err(Error::Invalid(_))));
}

#[test]
fn quota_validate_zero_forks() {
    let mut q = sample_quota();
    q.max_concurrent_forks = 0;
    assert!(matches!(q.validate(), Err(Error::Invalid(_))));
}

#[test]
fn quota_serde_roundtrip() {
    let q = sample_quota();
    let json = serde_json::to_string(&q).expect("json");
    let parsed: SandboxQuota = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, q);
}

// ---------------------------------------------------------------------------
// FleetPlacement tests
// ---------------------------------------------------------------------------

#[test]
fn fleet_placement_is_microvm_variants() {
    assert!(FleetPlacement::ChronoVmBurst.is_microvm());
    assert!(!FleetPlacement::LocalHost.is_microvm());
}

#[test]
fn fleet_placement_as_str_covers_all_variants() {
    assert_eq!(FleetPlacement::LocalHost.as_str(), "local_host");
    assert_eq!(FleetPlacement::ChronoVmBurst.as_str(), "chronovm_burst");
}

#[test]
fn fleet_placement_serde_roundtrip() {
    let loc = FleetPlacement::ChronoVmBurst;
    let json = serde_json::to_string(&loc).expect("json");
    assert_eq!(json, "\"chronovm_burst\"");
    let parsed: FleetPlacement = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, loc);
}

// ---------------------------------------------------------------------------
// PlacementReason tests
// ---------------------------------------------------------------------------

#[test]
fn placement_reason_as_str_covers_all_variants() {
    assert_eq!(PlacementReason::UntrustedWorkload.as_str(), "untrusted_workload");
    assert_eq!(PlacementReason::BurstWorkload.as_str(), "burst_workload");
    assert_eq!(PlacementReason::BrowserAutomation.as_str(), "browser_automation");
    assert_eq!(PlacementReason::VcpuCeilingExceeded.as_str(), "vcpu_ceiling_exceeded");
    assert_eq!(PlacementReason::MemoryCeilingExceeded.as_str(), "memory_ceiling_exceeded");
    assert_eq!(PlacementReason::OperatorOverride.as_str(), "operator_override");
    assert_eq!(PlacementReason::StaysLocal.as_str(), "stays_local");
}

#[test]
fn placement_reason_serde_roundtrip() {
    let reason = PlacementReason::BurstWorkload;
    let json = serde_json::to_string(&reason).expect("json");
    assert_eq!(json, "\"burst_workload\"");
    let parsed: PlacementReason = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, reason);
}

// ---------------------------------------------------------------------------
// PlacementRouter tests
// ---------------------------------------------------------------------------

#[test]
fn placement_router_default_offloads_untrusted() {
    let router = PlacementRouter::default();
    let inst = sample_instance();
    let decision = router.decide(&inst);
    assert!(decision.should_offload());
    assert_eq!(decision.location, FleetPlacement::ChronoVmBurst);
    assert_eq!(decision.reason, PlacementReason::UntrustedWorkload);
}

#[test]
fn placement_router_never_offload() {
    let router = PlacementRouter::never_offload();
    let inst = sample_instance();
    let decision = router.decide(&inst);
    assert!(!decision.should_offload());
    assert_eq!(decision.location, FleetPlacement::LocalHost);
}

#[test]
fn placement_router_always_offload() {
    let router = PlacementRouter::always_offload();
    let inst = InstanceDescriptor::lightweight("test");
    let decision = router.decide(&inst);
    assert!(decision.should_offload());
}

#[test]
fn placement_router_offload_isolation_required() {
    let router = PlacementRouter::default();
    let inst = InstanceDescriptor {
        requires_isolation: true,
        ..sample_instance()
    };
    let decision = router.decide(&inst);
    assert!(decision.should_offload());
    assert_eq!(decision.reason, PlacementReason::UntrustedWorkload);
}

#[test]
fn placement_router_offload_burst_build() {
    let router = PlacementRouter::default();
    let inst = InstanceDescriptor {
        trust_tier: 0,
        is_burst_build: true,
        ..sample_instance()
    };
    let decision = router.decide(&inst);
    assert!(decision.should_offload());
    assert_eq!(decision.reason, PlacementReason::BurstWorkload);
}

#[test]
fn placement_router_offload_browser_task() {
    let router = PlacementRouter::default();
    let inst = InstanceDescriptor {
        trust_tier: 0,
        is_browser_task: true,
        ..sample_instance()
    };
    let decision = router.decide(&inst);
    assert!(decision.should_offload());
    assert_eq!(decision.reason, PlacementReason::BrowserAutomation);
}

#[test]
fn placement_router_offload_vcpu_ceiling() {
    let router = PlacementRouter::default();
    let inst = InstanceDescriptor {
        trust_tier: 0,
        min_vcpus: 16,
        ..sample_instance()
    };
    let decision = router.decide(&inst);
    assert!(decision.should_offload());
    assert_eq!(decision.reason, PlacementReason::VcpuCeilingExceeded);
}

#[test]
fn placement_router_offload_mem_ceiling() {
    let router = PlacementRouter::default();
    let inst = InstanceDescriptor {
        trust_tier: 0,
        min_mem_mib: 8192,
        ..sample_instance()
    };
    let decision = router.decide(&inst);
    assert!(decision.should_offload());
    assert_eq!(decision.reason, PlacementReason::MemoryCeilingExceeded);
}

#[test]
fn placement_decision_should_offload() {
    let router = PlacementRouter::default();
    let inst = sample_instance();
    let decision = router.decide(&inst);
    assert!(decision.should_offload());
}

#[test]
fn placement_decision_sizing_clamp() {
    let inst = InstanceDescriptor {
        min_vcpus: 0,
        min_mem_mib: 0,
        ..sample_instance()
    };
    let router = PlacementRouter::default();
    let decision = router.decide(&inst);
    assert!(decision.vcpus >= 1);
    assert!(decision.mem_mib >= 512);
}

// ---------------------------------------------------------------------------
// InstanceState tests
// ---------------------------------------------------------------------------

#[test]
fn instance_state_as_str_covers_all_variants() {
    assert_eq!(InstanceState::Ready.as_str(), "ready");
    assert_eq!(InstanceState::Hibernated.as_str(), "hibernated");
    assert_eq!(InstanceState::Terminating.as_str(), "terminating");
    assert_eq!(InstanceState::Terminated.as_str(), "terminated");
}

#[test]
fn instance_state_serde_roundtrip() {
    let state = InstanceState::Hibernated;
    let json = serde_json::to_string(&state).expect("json");
    assert_eq!(json, "\"hibernated\"");
    let parsed: InstanceState = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, state);
}

// ---------------------------------------------------------------------------
// SandstormInstance tests
// ---------------------------------------------------------------------------

#[test]
fn sandstorm_instance_is_ready() {
    let inst = SandstormInstance {
        instance_id: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: "coding-agent".to_string(),
        state: InstanceState::Ready,
    };
    assert!(inst.is_ready());
    assert!(!inst.is_hibernated());
}

#[test]
fn sandstorm_instance_is_hibernated() {
    let inst = SandstormInstance {
        instance_id: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: "coding-agent".to_string(),
        state: InstanceState::Hibernated,
    };
    assert!(!inst.is_ready());
    assert!(inst.is_hibernated());
}

#[test]
fn sandstorm_instance_serde_roundtrip() {
    let inst = SandstormInstance {
        instance_id: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: "coding-agent".to_string(),
        state: InstanceState::Ready,
    };
    let json = serde_json::to_string(&inst).expect("json");
    let parsed: SandstormInstance = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, inst);
}

// ---------------------------------------------------------------------------
// InstanceDescriptor tests
// ---------------------------------------------------------------------------

#[test]
fn instance_descriptor_lightweight() {
    let inst = InstanceDescriptor::lightweight("test-agent");
    assert_eq!(inst.name, "test-agent");
    assert_eq!(inst.trust_tier, 0);
    assert!(!inst.requires_isolation);
    assert!(!inst.is_burst_build);
    assert!(!inst.is_browser_task);
    assert_eq!(inst.min_vcpus, 1);
    assert_eq!(inst.min_mem_mib, 512);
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
// Build command tests
// ---------------------------------------------------------------------------

#[test]
fn build_command_with_timeout_no_cwd() {
    let cmd = build_command_with_timeout("echo test", None, Some(30));
    assert!(cmd.contains("timeout 30"));
    assert!(cmd.contains("echo test"));
}

#[test]
fn build_command_with_timeout_no_timeout() {
    let cmd = build_command_with_timeout("echo test", None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn build_command_with_timeout_with_cwd() {
    let cmd = build_command_with_timeout("echo test", Some("/workspace"), None);
    assert!(cmd.contains("cd '/workspace'"));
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
    let raw = "output\n__SANDSTORM_CVM_EXIT__:0\n";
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
    let prov = ChronoVmSandstormProvider::from_api_key("test-key").expect("provider");
    assert_eq!(prov.engine().config().base_url, DEFAULT_BASE_URL);
}

#[tokio::test]
async fn provider_arc_succeeds() {
    let prov = ChronoVmSandstormProvider::arc(engine());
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
        "stdout": "output\n__SANDSTORM_CVM_EXIT__:42\n",
        "stderr": "",
        "exit_code": 0
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 42);
    assert!(outcome.stdout.contains("output"));
}