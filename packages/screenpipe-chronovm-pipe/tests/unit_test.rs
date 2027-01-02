use screenpipe_chronovm_pipe::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    derive_context_hash, encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit,
    map_status_error, shell_quote, ChronoVmClient, ChronoVmConfig, ChronoVmEngine,
    ChronoVmScreenpipeBackend, CreateSandboxRequest, Error, ErrorKind, ExecOutcome,
    ExecRequestPayload, PipeCheckpoint, PipeContextPayload, PipeOffloadDecision, PipeRunOutcome,
    PipeRunSpec, PipeSwarmReport, PipeTrustPolicy, ScreenpipeKvmBackend, ScreenpipePipeVm,
    API_KEY_ENV, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_SCREENPIPE_WORKDIR, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn backend() -> ChronoVmScreenpipeBackend {
    ChronoVmScreenpipeBackend::new(engine())
}

fn sample_policy() -> PipeTrustPolicy {
    PipeTrustPolicy::default_for_community_pipes()
}

fn sample_context() -> PipeContextPayload {
    PipeContextPayload::new()
        .with_ocr_frames(vec!["Hello".to_string()])
        .with_app_name("Firefox")
        .with_window_title("docs.rs")
}

fn sample_spec() -> PipeRunSpec {
    PipeRunSpec::new("extract-text", "echo hello")
        .with_cwd("/workspace")
        .with_env("PIPE_ID", "extract-text")
        .with_timeout(120)
}

fn sample_vm() -> ScreenpipePipeVm {
    ScreenpipePipeVm {
        pipe_id: "pipe-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        base_template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: DEFAULT_VCPUS,
        mem_mib: DEFAULT_MEM_MIB,
        sleeping: false,
    }
}

fn sample_outcome() -> PipeRunOutcome {
    PipeRunOutcome {
        pipe_id: "extract-text".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 5,
    }
}

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

#[test]
fn default_template_is_coding_agent() {
    assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
}

#[test]
fn default_base_url() {
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
}

#[test]
fn default_workdir_is_absolute() {
    assert!(DEFAULT_WORKDIR.starts_with('/'));
    assert_eq!(DEFAULT_WORKDIR, "/workspace");
    assert_eq!(DEFAULT_SCREENPIPE_WORKDIR, "/workspace");
}

#[test]
fn max_fanout_width_is_32() {
    assert_eq!(MAX_FANOUT_WIDTH, 32);
}

#[test]
fn exit_sentinel_prefix_is_screenpipe_specific() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__SCREENPIPE_CVM_EXIT__:");
}

#[test]
fn unknown_exit_code_is_zero() {
    assert_eq!(UNKNOWN_EXIT_CODE, 0);
}

#[test]
fn api_key_env_var_name() {
    assert_eq!(API_KEY_ENV, "CHRONOVM_API_KEY");
}

// ---------------------------------------------------------------------------
// PipeTrustPolicy tests
// ---------------------------------------------------------------------------

#[test]
fn policy_default_for_community_pipes() {
    let p = PipeTrustPolicy::default_for_community_pipes();
    assert!(p.offload_untrusted);
    assert!(p.offload_network_actions);
    assert!(p.offload_burst_compute);
    assert_eq!(p.burst_threshold_frames, 100);
    assert!(!p.force_offload_all);
    assert!(!p.force_local_only);
}

#[test]
fn policy_local_only() {
    let p = PipeTrustPolicy::local_only();
    assert!(p.force_local_only);
    assert!(!p.offload_untrusted);
    assert_eq!(p.burst_threshold_frames, u64::MAX);
}

#[test]
fn policy_offload_all() {
    let p = PipeTrustPolicy::offload_all();
    assert!(p.force_offload_all);
    assert_eq!(p.burst_threshold_frames, 0);
}

#[test]
fn policy_with_burst_threshold() {
    let p = PipeTrustPolicy::default_for_community_pipes().with_burst_threshold(50);
    assert_eq!(p.burst_threshold_frames, 50);
}

#[test]
fn policy_decide_force_local_only_wins() {
    let p = PipeTrustPolicy::local_only();
    let d = p.decide(true, true, true, 1000);
    assert!(!d.should_offload());
}

#[test]
fn policy_decide_force_offload_all_wins() {
    let p = PipeTrustPolicy::offload_all();
    let d = p.decide(false, false, false, 0);
    assert!(d.should_offload());
    assert!(d.reason().is_some());
}

#[test]
fn policy_decide_untrusted_offloads() {
    let p = PipeTrustPolicy::default_for_community_pipes();
    let d = p.decide(true, false, false, 0);
    assert!(d.should_offload());
    assert_eq!(d.reason(), Some("untrusted community pipe"));
}

#[test]
fn policy_decide_network_offloads() {
    let p = PipeTrustPolicy::default_for_community_pipes();
    let d = p.decide(false, true, false, 0);
    assert!(d.should_offload());
    assert_eq!(d.reason(), Some("network or browser actions"));
}

#[test]
fn policy_decide_browser_offloads() {
    let p = PipeTrustPolicy::default_for_community_pipes();
    let d = p.decide(false, false, true, 0);
    assert!(d.should_offload());
}

#[test]
fn policy_decide_burst_offloads() {
    let p = PipeTrustPolicy::default_for_community_pipes();
    let d = p.decide(false, false, false, 150);
    assert!(d.should_offload());
    assert!(d.reason().is_some());
    assert!(d.reason().unwrap().contains("burst"));
}

#[test]
fn policy_decide_below_burst_threshold_runs_local() {
    let p = PipeTrustPolicy::default_for_community_pipes();
    let d = p.decide(false, false, false, 50);
    assert!(!d.should_offload());
}

#[test]
fn policy_decide_trusted_no_actions_runs_local() {
    let p = PipeTrustPolicy::default_for_community_pipes();
    let d = p.decide(false, false, false, 0);
    assert!(!d.should_offload());
}

#[test]
fn decision_run_local_display() {
    assert_eq!(PipeOffloadDecision::RunLocal.to_string(), "run_local");
}

#[test]
fn decision_offload_display() {
    let d = PipeOffloadDecision::OffloadToKvm("test".to_string());
    assert!(d.to_string().contains("offload_to_kvm"));
    assert!(d.to_string().contains("test"));
}

#[test]
fn decision_serde_roundtrip() {
    let d1 = PipeOffloadDecision::RunLocal;
    let json = serde_json::to_string(&d1).expect("serialize");
    let back: PipeOffloadDecision = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, d1);

    let d2 = PipeOffloadDecision::OffloadToKvm("reason".to_string());
    let json = serde_json::to_string(&d2).expect("serialize");
    let back: PipeOffloadDecision = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, d2);
}

// ---------------------------------------------------------------------------
// PipeContextPayload tests
// ---------------------------------------------------------------------------

#[test]
fn context_new_is_empty() {
    let c = PipeContextPayload::new();
    assert!(c.ocr_frames.is_empty());
    assert!(c.transcript_chunks.is_empty());
    assert!(c.app_name.is_none());
    assert!(c.window_title.is_none());
    assert!(c.metadata.is_empty());
}

#[test]
fn context_builder_chain() {
    let c = sample_context()
        .with_transcript_chunks(vec!["chat".to_string()])
        .with_metadata("key", "value");
    assert_eq!(c.ocr_frames.len(), 1);
    assert_eq!(c.transcript_chunks.len(), 1);
    assert_eq!(c.app_name.as_deref(), Some("Firefox"));
    assert_eq!(c.window_title.as_deref(), Some("docs.rs"));
    assert_eq!(c.metadata.get("key").map(String::as_str), Some("value"));
}

#[test]
fn context_json_roundtrip() {
    let c = sample_context();
    let bytes = c.to_json().expect("serialize");
    let back = PipeContextPayload::from_json(&bytes).expect("deserialize");
    assert_eq!(back, c);
}

#[test]
fn context_invalid_json_is_error() {
    assert!(PipeContextPayload::from_json(b"not json").is_err());
}

#[test]
fn context_validate_ok() {
    assert!(sample_context().validate().is_ok());
}

#[test]
fn context_validate_empty_ok() {
    assert!(PipeContextPayload::new().validate().is_ok());
}

#[test]
fn context_serde_roundtrip() {
    let c = sample_context();
    let json = serde_json::to_string(&c).expect("serialize");
    let back: PipeContextPayload = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, c);
}

#[test]
fn derive_context_hash_deterministic() {
    let c = sample_context();
    let h1 = derive_context_hash(&c);
    let h2 = derive_context_hash(&c);
    assert_eq!(h1, h2);
    assert_eq!(h1.len(), 22);
}

#[test]
fn derive_context_hash_different_payloads() {
    let c1 = PipeContextPayload::new().with_app_name("Firefox");
    let c2 = PipeContextPayload::new().with_app_name("Chrome");
    assert_ne!(derive_context_hash(&c1), derive_context_hash(&c2));
}

// ---------------------------------------------------------------------------
// PipeRunSpec tests
// ---------------------------------------------------------------------------

#[test]
fn run_spec_new_defaults() {
    let s = PipeRunSpec::new("test-pipe", "echo hi");
    assert_eq!(s.pipe_id, "test-pipe");
    assert_eq!(s.command, "echo hi");
    assert!(s.cwd.is_none());
    assert!(s.env.is_empty());
    assert_eq!(s.timeout_secs, 300);
}

#[test]
fn run_spec_builder_chain() {
    let s = sample_spec().with_env("EXTRA", "1").with_timeout(60);
    assert_eq!(s.cwd.as_deref(), Some("/workspace"));
    assert_eq!(s.env.len(), 2);
    assert_eq!(s.timeout_secs, 60);
}

#[test]
fn run_spec_validate_ok() {
    assert!(sample_spec().validate().is_ok());
}

#[test]
fn run_spec_validate_empty_pipe_id() {
    let s = PipeRunSpec::new("", "echo hi");
    assert!(s.validate().is_err());
}

#[test]
fn run_spec_validate_empty_command() {
    let s = PipeRunSpec::new("p", "   ");
    let err = s.validate().expect_err("must fail");
    assert!(err.to_string().contains("command"));
}

#[test]
fn run_spec_validate_empty_env_key() {
    let s = PipeRunSpec::new("p", "echo hi").with_env("", "v");
    let err = s.validate().expect_err("must fail");
    assert!(err.to_string().contains("env keys"));
}

#[test]
fn run_spec_validate_zero_timeout() {
    let s = PipeRunSpec::new("p", "echo hi").with_timeout(0);
    let err = s.validate().expect_err("must fail");
    assert!(err.to_string().contains("timeout_secs"));
}

#[test]
fn run_spec_serde_roundtrip() {
    let s = sample_spec();
    let json = serde_json::to_string(&s).expect("serialize");
    let back: PipeRunSpec = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, s);
}

// ---------------------------------------------------------------------------
// PipeRunOutcome tests
// ---------------------------------------------------------------------------

#[test]
fn outcome_is_success() {
    assert!(sample_outcome().is_success());
}

#[test]
fn outcome_nonzero_exit_is_failure() {
    let mut o = sample_outcome();
    o.exit_code = 1;
    assert!(!o.is_success());
}

#[test]
fn outcome_serde_roundtrip() {
    let o = sample_outcome();
    let json = serde_json::to_string(&o).expect("serialize");
    let back: PipeRunOutcome = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, o);
}

// ---------------------------------------------------------------------------
// PipeCheckpoint tests
// ---------------------------------------------------------------------------

#[test]
fn checkpoint_new_fields() {
    let ckpt = PipeCheckpoint::new("pipe-1", "ckpt-1", "screenpipe:pipe-1:after");
    assert_eq!(ckpt.pipe_id, "pipe-1");
    assert_eq!(ckpt.checkpoint_id, "ckpt-1");
    assert_eq!(ckpt.cache_key, "screenpipe:pipe-1:after");
}

#[test]
fn checkpoint_validate_ok() {
    let ckpt = PipeCheckpoint::new("p", "c", "k");
    assert!(ckpt.validate().is_ok());
}

#[test]
fn checkpoint_validate_empty_pipe_id() {
    let ckpt = PipeCheckpoint::new(" ", "c", "k");
    assert!(matches!(ckpt.validate(), Err(Error::Invalid(_))));
}

#[test]
fn checkpoint_validate_empty_checkpoint_id() {
    let ckpt = PipeCheckpoint::new("p", "", "k");
    assert!(matches!(ckpt.validate(), Err(Error::Invalid(_))));
}

#[test]
fn checkpoint_validate_empty_cache_key() {
    let ckpt = PipeCheckpoint::new("p", "c", "");
    assert!(matches!(ckpt.validate(), Err(Error::Invalid(_))));
}

#[test]
fn checkpoint_serde_roundtrip() {
    let ckpt = PipeCheckpoint::new("p", "c", "k");
    let json = serde_json::to_string(&ckpt).expect("serialize");
    let back: PipeCheckpoint = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, ckpt);
}

// ---------------------------------------------------------------------------
// PipeSwarmReport tests
// ---------------------------------------------------------------------------

#[test]
fn swarm_report_all_passed() {
    let report = PipeSwarmReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome(), sample_outcome()],
        passed: 2,
        failed: 0,
    };
    assert!(report.all_passed());
}

#[test]
fn swarm_report_empty_is_not_all_passed() {
    let report = PipeSwarmReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn swarm_report_retally_counts_failures() {
    let mut report = PipeSwarmReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome(), sample_outcome()],
        passed: 0,
        failed: 0,
    };
    report.outcomes[1].exit_code = 2;
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 1);
    assert!(!report.all_passed());
}

#[test]
fn swarm_report_serde_roundtrip() {
    let report = PipeSwarmReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome()],
        passed: 1,
        failed: 0,
    };
    let json = serde_json::to_string(&report).expect("serialize");
    let back: PipeSwarmReport = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, report);
}

// ---------------------------------------------------------------------------
// ScreenpipePipeVm handle tests
// ---------------------------------------------------------------------------

#[test]
fn vm_is_ready_when_not_sleeping() {
    assert!(sample_vm().is_ready());
}

#[test]
fn vm_not_ready_when_sleeping() {
    let mut vm = sample_vm();
    vm.sleeping = true;
    assert!(!vm.is_ready());
}

#[test]
fn vm_serde_roundtrip() {
    let vm = sample_vm();
    let json = serde_json::to_string(&vm).expect("serialize");
    let back: ScreenpipePipeVm = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, vm);
}

// ---------------------------------------------------------------------------
// ChronoVmConfig tests
// ---------------------------------------------------------------------------

#[test]
fn config_trims_trailing_slashes() {
    let c = ChronoVmConfig::new("https://example.com///", "k");
    assert_eq!(c.base_url, "https://example.com");
}

#[test]
fn config_defaults() {
    let c = ChronoVmConfig::new("https://example.com", "k");
    assert_eq!(c.template, DEFAULT_TEMPLATE);
    assert_eq!(c.vcpus, DEFAULT_VCPUS);
    assert_eq!(c.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(c.workdir, DEFAULT_WORKDIR);
}

#[test]
fn config_builder_overrides() {
    let c = ChronoVmConfig::new("https://example.com", "k")
        .with_template("t")
        .with_vcpus(4)
        .with_mem_mib(8192)
        .with_workdir("/tmp");
    assert_eq!(c.template, "t");
    assert_eq!(c.vcpus, 4);
    assert_eq!(c.mem_mib, 8192);
    assert_eq!(c.workdir, "/tmp");
}

#[test]
fn config_missing_api_key_errors() {
    assert!(ChronoVmConfig::from_lookup("__SCREENPIPE_TEST_ABSENT_KEY__").is_none());
}

#[test]
fn config_from_env_requires_api_key() {
    std::env::remove_var(API_KEY_ENV);
    let err = ChronoVmConfig::from_env().expect_err("must fail");
    assert!(matches!(err, Error::MissingApiKey));
}

// ---------------------------------------------------------------------------
// ChronoVmClient tests
// ---------------------------------------------------------------------------

#[test]
fn client_new_and_base_url() {
    let client = ChronoVmClient::new(cfg()).expect("client");
    assert_eq!(client.base_url(), "https://example.com");
    assert_eq!(client.config().api_key, "k");
}

#[test]
fn client_from_api_key_uses_default_url() {
    let client = ChronoVmClient::from_api_key("k").expect("client");
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
}

#[test]
fn client_collection_url_strips_leading_slash() {
    let client = ChronoVmClient::new(cfg()).expect("client");
    assert_eq!(
        client.collection_url("/edge/v1/sandboxes"),
        "https://example.com/edge/v1/sandboxes"
    );
}

#[test]
fn client_sandbox_subpath_formats() {
    let client = ChronoVmClient::new(cfg()).expect("client");
    assert_eq!(
        client.sandbox_subpath("sbx-1", "/sleep"),
        "https://example.com/edge/v1/sandboxes/sbx-1/sleep"
    );
    assert_eq!(
        client.sandbox_subpath("sbx-1", "wake"),
        "https://example.com/edge/v1/sandboxes/sbx-1/wake"
    );
}

#[test]
fn create_sandbox_request_serializes() {
    let req = CreateSandboxRequest {
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_value(&req).expect("serialize");
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 2);
    assert_eq!(json["mem_mib"], 2048);
}

#[test]
fn exec_request_payload_serializes() {
    let payload = ExecRequestPayload {
        command: "echo hi".to_string(),
    };
    let json = serde_json::to_value(&payload).expect("serialize");
    assert_eq!(json["command"], "echo hi");
}

// ---------------------------------------------------------------------------
// Shell quoting & command building tests
// ---------------------------------------------------------------------------

#[test]
fn shell_quote_basic() {
    assert_eq!(shell_quote("abc"), "'abc'");
}

#[test]
fn shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn shell_quote_preserves_spaces_and_dollars() {
    assert_eq!(shell_quote("a b $HOME"), "'a b $HOME'");
}

#[test]
fn env_export_wraps_key_and_value() {
    assert_eq!(
        build_env_export("KEY", "value with space"),
        "export 'KEY'='value with space'"
    );
}

#[test]
fn env_and_cwd_command_ordering() {
    let cmd = build_env_and_cwd_command("run-me", Some("/workspace"), &[("A", "1"), ("B", "2")]);
    assert_eq!(
        cmd,
        "cd '/workspace' && export 'A'='1' && export 'B'='2' && run-me"
    );
}

#[test]
fn env_and_cwd_command_skips_empty_cwd() {
    let cmd = build_env_and_cwd_command("run-me", Some("   "), &[]);
    assert_eq!(cmd, "run-me");
}

#[test]
fn command_with_timeout_cwd_and_timeout() {
    let cmd = build_command_with_timeout("build", Some("/workspace"), Some(60));
    assert!(cmd.starts_with("timeout 60 sh -c "));
    let suffix = &cmd["timeout 60 sh -c ".len()..];
    assert_eq!(suffix, r"'cd '\''/workspace'\'' && build'");
}

#[test]
fn command_with_zero_timeout_is_bare() {
    let cmd = build_command_with_timeout("build", None, Some(0));
    assert_eq!(cmd, "build");
}

#[test]
fn wrapped_command_appends_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.starts_with("(echo hi)"));
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
}

#[test]
fn write_file_script_embeds_b64_and_mkdir() {
    let script = build_write_file_script("/workspace/a.txt", "aGk=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
    assert!(script.contains("aGk="));
}

#[test]
fn read_file_script_is_base64_cat() {
    let script = build_read_file_script("/workspace/a.txt");
    assert!(script.starts_with("base64 "));
    assert!(script.contains("'/workspace/a.txt'"));
}

#[test]
fn mkdir_script_quotes_path() {
    assert_eq!(build_mkdir_script("/workspace dir"), "mkdir -p '/workspace dir'");
}

// ---------------------------------------------------------------------------
// Sentinel extraction & base64 tests
// ---------------------------------------------------------------------------

#[test]
fn extract_exit_code_strips_sentinel_line() {
    let raw = format!("hello\nworld\n{EXIT_SENTINEL_PREFIX}3\n");
    let (clean, code) = extract_exit_code(&raw);
    assert_eq!(code, 3);
    assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
    assert!(clean.contains("hello"));
}

#[test]
fn extract_exit_code_missing_sentinel_defaults_zero() {
    let (clean, code) = extract_exit_code("plain output\n");
    assert_eq!(code, 0);
    assert!(clean.contains("plain output"));
}

#[test]
fn extract_exit_code_cmd_done_fallback() {
    let raw = "out\n__CMD_DONE__:7\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 7);
    assert!(!clean.contains("__CMD_DONE__"));
}

#[test]
fn extract_exit_code_sentinel_wins_over_cmd_done() {
    let raw = format!("out\n{EXIT_SENTINEL_PREFIX}1\n__CMD_DONE__:0\n");
    let (_, code) = extract_exit_code(&raw);
    assert_eq!(code, 1);
}

#[test]
fn extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(clean, "");
    assert_eq!(code, 0);
}

#[test]
fn base64_roundtrip() {
    let bytes = b"screenpipe\x00\xff bytes";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
}

#[test]
fn base64_lenient_strips_whitespace() {
    let encoded = encode_base64(b"screenpipe");
    let mut padded = String::with_capacity(encoded.len() * 2);
    for (i, ch) in encoded.chars().enumerate() {
        if i % 3 == 0 {
            padded.push('\n');
        }
        padded.push(ch);
        padded.push(' ');
    }
    assert_eq!(
        decode_base64_lenient(&padded).as_deref(),
        Some(&b"screenpipe"[..])
    );
}

#[test]
fn base64_empty_payload() {
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
}

#[test]
fn base64_invalid_payload_is_none() {
    assert!(decode_base64_lenient("!!!!not-base64!!!!").is_none());
}

#[test]
fn exec_outcome_success_helper() {
    let ok = ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(ok.is_success());
}

#[test]
fn is_timeout_exit_codes() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// Checkpoint id extraction & error mapping tests
// ---------------------------------------------------------------------------

#[test]
fn extract_checkpoint_id_from_daemon() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "ckpt-9"}});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-9"));
}

#[test]
fn extract_checkpoint_id_top_level_variants() {
    let v = serde_json::json!({"checkpoint_id": "ckpt-8"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-8"));
}

#[test]
fn extract_checkpoint_id_missing() {
    let v = serde_json::json!({"nothing": 1});
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn map_status_error_unauthorized_is_denied() {
    let err = map_status_error(reqwest::StatusCode::from_u16(401).expect("status"), "nope", "exec");
    assert!(matches!(err, Error::Denied(_)));
}

#[test]
fn map_status_error_not_found_is_unavailable() {
    let err =
        map_status_error(reqwest::StatusCode::from_u16(404).expect("status"), "gone", "exec");
    assert!(matches!(err, Error::Unavailable(_)));
}

#[test]
fn map_status_error_conflict_is_invalid() {
    let err =
        map_status_error(reqwest::StatusCode::from_u16(409).expect("status"), "dupe", "exec");
    assert!(matches!(err, Error::Invalid(_)));
}

#[test]
fn map_status_error_server_error_is_http() {
    let err =
        map_status_error(reqwest::StatusCode::from_u16(500).expect("status"), "boom", "exec");
    assert!(matches!(err, Error::Http { .. }));
}

// ---------------------------------------------------------------------------
// Error taxonomy tests
// ---------------------------------------------------------------------------

#[test]
fn error_kind_classification() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::State("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
}

#[test]
fn error_display_strings() {
    assert_eq!(Error::Invalid("bad".into()).to_string(), "invalid: bad");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn error_missing_api_key_message_mentions_env_var() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
}

#[tokio::test]
async fn error_from_reqwest_maps_to_http() {
    let client = reqwest::Client::builder().build().expect("client");
    let err = client
        .get("http://127.0.0.1:1/unreachable")
        .send()
        .await
        .expect_err("must fail");
    let mapped: Error = err.into();
    assert!(matches!(mapped, Error::Http { .. }));
}

// ---------------------------------------------------------------------------
// Offline engine registry tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn engine_new_sets_defaults() {
    let e = engine();
    assert_eq!(e.config().template, DEFAULT_TEMPLATE);
    assert_eq!(e.tracked_sandbox_count().await, 0);
    assert!(e.tracked_sandbox_names().await.is_empty());
}

#[tokio::test]
async fn engine_register_and_resolve() {
    let e = engine();
    e.register_sandbox("pipe-1", "sbx-1".to_string()).await;
    assert_eq!(e.resolve_sandbox_id("pipe-1").await, "sbx-1");
    assert_eq!(e.tracked_sandbox_count().await, 1);
}

#[tokio::test]
async fn engine_resolve_unknown_name_echoes_input() {
    let e = engine();
    assert_eq!(e.resolve_sandbox_id("ghost").await, "ghost");
}

#[tokio::test]
async fn engine_unregister_take() {
    let e = engine();
    e.register_sandbox("pipe-1", "sbx-1".to_string()).await;
    let taken = e.unregister_take_sandbox("pipe-1").await;
    assert_eq!(taken.as_deref(), Some("sbx-1"));
    assert_eq!(e.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn engine_tracked_names_sorted() {
    let e = engine();
    e.register_sandbox("b-pipe", "sbx-2".to_string()).await;
    e.register_sandbox("a-pipe", "sbx-1".to_string()).await;
    assert_eq!(e.tracked_sandbox_names().await, vec!["a-pipe", "b-pipe"]);
}

#[tokio::test]
async fn engine_destroy_registered_unknown_is_ok() {
    let e = engine();
    e.destroy_registered_sandbox("never-existed").await.expect("idempotent");
}

#[tokio::test]
async fn engine_destroy_all_empty_is_ok() {
    let e = engine();
    e.destroy_all_sandboxes().await.expect("empty cleanup");
}

#[tokio::test]
async fn engine_clone_for_parallel_is_isolated() {
    let e = engine();
    e.register_sandbox("pipe-1", "sbx-1".to_string()).await;
    let clone = e.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("variant-0", "sbx-9".to_string()).await;
    assert_eq!(e.tracked_sandbox_count().await, 1);
    assert_eq!(clone.tracked_sandbox_count().await, 1);
    assert_eq!(e.resolve_sandbox_id("variant-0").await, "variant-0");
}

#[tokio::test]
async fn engine_clone_for_parallel_shares_config() {
    let e = engine();
    let clone = e.clone_for_parallel();
    assert_eq!(clone.config().base_url, e.config().base_url);
    assert_eq!(clone.config().api_key, e.config().api_key);
}

// ---------------------------------------------------------------------------
// Offline ChronoVmScreenpipeBackend domain tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn backend_name() {
    assert_eq!(backend().backend_name(), "chronovm-screenpipe-backend");
}

#[tokio::test]
async fn backend_new_empty_trackers() {
    let b = backend();
    assert_eq!(b.tracked_vm_count().await, 0);
    assert_eq!(b.tracked_checkpoint_count().await, 0);
    assert!(b.get_vm("pipe-1").await.is_none());
}

#[tokio::test]
async fn backend_from_api_key() {
    let b = ChronoVmScreenpipeBackend::from_api_key("k").expect("backend");
    assert_eq!(b.engine().config().api_key, "k");
}

#[tokio::test]
async fn backend_arc_construction() {
    let b = ChronoVmScreenpipeBackend::arc(engine());
    assert_eq!(b.tracked_vm_count().await, 0);
}

#[tokio::test]
async fn backend_execute_pipe_unknown_pipe_state_error() {
    let b = backend();
    let err = b
        .execute_pipe("ghost", &sample_spec())
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
    assert!(err.to_string().contains("ghost"));
}

#[tokio::test]
async fn backend_execute_pipe_empty_pipe_id_invalid() {
    let b = backend();
    let err = b
        .execute_pipe("  ", &sample_spec())
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn backend_execute_pipe_invalid_spec_propagates() {
    let b = backend();
    b.engine()
        .register_sandbox("pipe-1", "sbx-1".to_string())
        .await;
    let mut spec = sample_spec();
    spec.command = "".to_string();
    let err = b.execute_pipe("pipe-1", &spec).await.expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn backend_provision_empty_pipe_id_invalid() {
    let b = backend();
    let err = b
        .provision_pipe_vm("", "/workspace", &sample_policy())
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn backend_provision_relative_workdir_invalid() {
    let b = backend();
    let err = b
        .provision_pipe_vm("p", "workspace", &sample_policy())
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn backend_sync_context_empty_pipe_id_invalid() {
    let b = backend();
    let err = b
        .sync_context_json("", &sample_context())
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn backend_read_pipe_output_empty_path_invalid() {
    let b = backend();
    let err = b.read_pipe_output("pipe-1", "  ").await.expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn backend_snapshot_empty_cache_key_invalid() {
    let b = backend();
    let err = b
        .snapshot_pipe_state("pipe-1", "")
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn backend_fanout_empty_variants_invalid() {
    let b = backend();
    let ckpt = PipeCheckpoint::new("pipe-1", "ckpt-1", "k");
    let err = b
        .fanout_pipe_variants_cow("pipe-1", &ckpt, &[])
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn backend_fanout_too_wide_invalid() {
    let b = backend();
    let ckpt = PipeCheckpoint::new("pipe-1", "ckpt-1", "k");
    let variants: Vec<PipeRunSpec> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| PipeRunSpec::new(format!("v{i}"), "true"))
        .collect();
    let err = b
        .fanout_pipe_variants_cow("pipe-1", &ckpt, &variants)
        .await
        .expect_err("must fail");
    let msg = err.to_string();
    assert!(msg.contains("exceeds max"));
}

#[tokio::test]
async fn backend_fanout_checkpoint_owner_mismatch() {
    let b = backend();
    let ckpt = PipeCheckpoint::new("other-pipe", "ckpt-1", "screenpipe:other-pipe:k");
    let err = b
        .fanout_pipe_variants_cow("pipe-1", &ckpt, &[sample_spec()])
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn backend_sleep_unknown_pipe_state_error() {
    let b = backend();
    let err = b.sleep_between_triggers("ghost").await.expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn backend_wake_unknown_pipe_state_error() {
    let b = backend();
    let err = b.wake_for_trigger("ghost").await.expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn backend_destroy_unknown_pipe_is_ok() {
    let b = backend();
    b.destroy_pipe_vm("never-existed").await.expect("idempotent");
    assert_eq!(b.tracked_vm_count().await, 0);
}

#[tokio::test]
async fn backend_destroy_all_empty_is_ok() {
    let b = backend();
    b.destroy_all().await.expect("empty teardown");
}

#[tokio::test]
async fn backend_track_and_get_checkpoint() {
    let b = backend();
    let ckpt = PipeCheckpoint::new("pipe-1", "ckpt-1", "screenpipe:pipe-1:after");
    b.track_checkpoint(&ckpt).await;
    let got = b.get_checkpoint("screenpipe:pipe-1:after").await;
    assert_eq!(got, Some(ckpt));
    assert_eq!(b.tracked_checkpoint_count().await, 1);
    assert!(b.get_checkpoint("missing").await.is_none());
}

#[tokio::test]
async fn backend_trait_object_usage() {
    let b: Box<dyn ScreenpipeKvmBackend> = Box::new(backend());
    assert_eq!(b.backend_name(), "chronovm-screenpipe-backend");
}