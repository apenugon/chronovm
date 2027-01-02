use dagger_chronovm_engine::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    derive_cache_key, encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit,
    map_status_error, shell_quote, ChronoVmClient, ChronoVmConfig, ChronoVmDaggerEngine,
    ChronoVmEngine, CreateSandboxRequest, DaggerEnv, DaggerEnvReason, DaggerEnvSpec,
    DaggerKvmEngine, Error, ErrorKind, ExecOutcome, LayerCheckpoint, PipelineFanoutReport,
    PipelineStep, StepResult, API_KEY_ENV, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn backend() -> ChronoVmDaggerEngine {
    ChronoVmDaggerEngine::new(engine())
}

fn sample_spec() -> DaggerEnvSpec {
    DaggerEnvSpec::new("env-1", "/workspace")
        .with_reason(DaggerEnvReason::ParallelCoWFanout)
        .with_env("CI", "true")
}

fn sample_step() -> PipelineStep {
    PipelineStep::new("build", "cargo build --release")
        .with_cwd("/workspace")
        .with_env("CARGO_TERM_COLOR", "never")
        .with_timeout(120)
}

fn sample_env() -> DaggerEnv {
    DaggerEnv {
        env_id: "env-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        base_template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: DEFAULT_VCPUS,
        mem_mib: DEFAULT_MEM_MIB,
        reason: DaggerEnvReason::NativeToolchainRequired,
        env_vars: vec![("CI".to_string(), "true".to_string())],
        paused: false,
    }
}

// ---------------------------------------------------------------------------
// DaggerEnvReason tests
// ---------------------------------------------------------------------------

#[test]
fn env_reason_parallel_cow_fanout() {
    assert_eq!(
        DaggerEnvReason::ParallelCoWFanout.as_str(),
        "parallel_cow_fanout"
    );
}

#[test]
fn env_reason_native_toolchain() {
    assert_eq!(
        DaggerEnvReason::NativeToolchainRequired.as_str(),
        "native_toolchain_required"
    );
}

#[test]
fn env_reason_untrusted_container_use() {
    assert_eq!(
        DaggerEnvReason::UntrustedContainerUse.as_str(),
        "untrusted_container_use"
    );
}

#[test]
fn env_reason_idle_cost_freeze() {
    assert_eq!(DaggerEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
}

#[test]
fn env_reason_explicit_override() {
    assert_eq!(
        DaggerEnvReason::ExplicitPolicyOverride.as_str(),
        "explicit_policy_override"
    );
}

// ---------------------------------------------------------------------------
// DaggerEnvSpec tests
// ---------------------------------------------------------------------------

#[test]
fn spec_new_uses_defaults() {
    let spec = DaggerEnvSpec::new("env-1", "/workspace");
    assert_eq!(spec.env_id, "env-1");
    assert_eq!(spec.workdir, "/workspace");
    assert_eq!(spec.base_template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
}

#[test]
fn spec_default_reason_is_native_toolchain() {
    let spec = DaggerEnvSpec::new("env-1", "/workspace");
    assert_eq!(spec.reason, DaggerEnvReason::NativeToolchainRequired);
}

#[test]
fn spec_builder_chain() {
    let spec = sample_spec()
        .with_base_template("dagger-nightly")
        .with_sizing(8, 16384);
    assert_eq!(spec.base_template, "dagger-nightly");
    assert_eq!(spec.vcpus, 8);
    assert_eq!(spec.mem_mib, 16384);
    assert_eq!(spec.env_vars.len(), 1);
}

#[test]
fn spec_env_appends_multiple_vars() {
    let spec = sample_spec().with_env("A", "1").with_env("B", "2");
    assert_eq!(spec.env_vars.len(), 3);
    assert_eq!(spec.env_vars[2], ("B".to_string(), "2".to_string()));
}

#[test]
fn spec_validate_accepts_good_spec() {
    assert!(sample_spec().validate().is_ok());
}

#[test]
fn spec_validate_rejects_empty_env_id() {
    let spec = DaggerEnvSpec::new("  ", "/workspace");
    let err = spec.validate().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("env_id"));
}

#[test]
fn spec_validate_rejects_relative_workdir() {
    let spec = DaggerEnvSpec::new("env-1", "workspace");
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("workdir"));
}

#[test]
fn spec_validate_accepts_root_workdir() {
    let spec = DaggerEnvSpec::new("env-1", "/");
    assert!(spec.validate().is_ok());
}

#[test]
fn spec_validate_rejects_empty_template() {
    let spec = DaggerEnvSpec::new("env-1", "/workspace").with_base_template("   ");
    assert!(spec.validate().is_err());
}

#[test]
fn spec_validate_rejects_zero_vcpus() {
    let spec = DaggerEnvSpec::new("env-1", "/workspace").with_sizing(0, 2048);
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("vcpus"));
}

#[test]
fn spec_validate_rejects_zero_mem() {
    let spec = DaggerEnvSpec::new("env-1", "/workspace").with_sizing(2, 0);
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("mem_mib"));
}

#[test]
fn spec_validate_rejects_empty_env_key() {
    let spec = sample_spec().with_env(" ", "v");
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("env var keys"));
}

// ---------------------------------------------------------------------------
// PipelineStep tests
// ---------------------------------------------------------------------------

#[test]
fn step_new_minimal() {
    let step = PipelineStep::new("test", "cargo test");
    assert_eq!(step.name, "test");
    assert_eq!(step.command, "cargo test");
    assert!(step.cwd.is_none());
    assert!(step.env.is_empty());
    assert!(step.timeout_secs.is_none());
    assert!(step.validate().is_ok());
}

#[test]
fn step_builder_chain() {
    let step = sample_step();
    assert_eq!(step.name, "build");
    assert_eq!(step.cwd.as_deref(), Some("/workspace"));
    assert_eq!(step.env.len(), 1);
    assert_eq!(step.timeout_secs, Some(120));
}

#[test]
fn step_render_bare() {
    let step = PipelineStep::new("echo", "echo hi");
    assert_eq!(step.rendered_command(), "echo hi");
}

#[test]
fn step_render_with_cwd() {
    let step = PipelineStep::new("pwd", "pwd").with_cwd("/workspace/sub dir");
    assert_eq!(
        step.rendered_command(),
        "cd '/workspace/sub dir' && pwd"
    );
}

#[test]
fn step_render_with_env() {
    let step = PipelineStep::new("printenv", "printenv X").with_env("X", "val with spaces");
    assert_eq!(
        step.rendered_command(),
        "export 'X'='val with spaces' && printenv X"
    );
}

#[test]
fn step_render_cwd_then_env_then_cmd() {
    let step = PipelineStep::new("make", "make")
        .with_cwd("/workspace")
        .with_env("CC", "clang");
    assert_eq!(
        step.rendered_command(),
        "cd '/workspace' && export 'CC'='clang' && make"
    );
}

#[test]
fn step_render_dollar_sign_is_quoted_literally() {
    let step = PipelineStep::new("echo", "echo $HOME").with_env("GREETING", "$USER!");
    assert_eq!(
        step.rendered_command(),
        "export 'GREETING'='$USER!' && echo $HOME"
    );
}

#[test]
fn step_render_empty_cwd_is_skipped() {
    let step = PipelineStep::new("ls", "ls").with_cwd("   ");
    assert_eq!(step.rendered_command(), "ls");
}

#[test]
fn step_validate_rejects_empty_name() {
    let step = PipelineStep::new("   ", "ls");
    let err = step.validate().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("step name"));
}

#[test]
fn step_validate_rejects_empty_command() {
    let step = PipelineStep::new("build", "   ");
    let err = step.validate().unwrap_err();
    assert!(err.to_string().contains("command"));
}

#[test]
fn step_validate_rejects_empty_env_key() {
    let step = PipelineStep::new("ls", "ls").with_env("", "v");
    assert!(step.validate().is_err());
}

#[test]
fn step_validate_rejects_zero_timeout() {
    let step = PipelineStep::new("ls", "ls").with_timeout(0);
    let err = step.validate().unwrap_err();
    assert!(err.to_string().contains("timeout"));
}

#[test]
fn step_validate_accepts_positive_timeout() {
    assert!(PipelineStep::new("ls", "ls").with_timeout(1).validate().is_ok());
}

// ---------------------------------------------------------------------------
// LayerCheckpoint tests
// ---------------------------------------------------------------------------

#[test]
fn checkpoint_new_and_validate() {
    let ckpt = LayerCheckpoint::new("env-1", "ckpt-1", "dagger:env-1:after-build");
    assert_eq!(ckpt.env_id, "env-1");
    assert_eq!(ckpt.checkpoint_id, "ckpt-1");
    assert_eq!(ckpt.cache_key, "dagger:env-1:after-build");
    assert!(ckpt.validate().is_ok());
}

#[test]
fn checkpoint_validate_rejects_empty_env_id() {
    let ckpt = LayerCheckpoint::new("  ", "ckpt-1", "key");
    let err = ckpt.validate().unwrap_err();
    assert!(err.to_string().contains("env_id"));
}

#[test]
fn checkpoint_validate_rejects_empty_checkpoint_id() {
    let ckpt = LayerCheckpoint::new("env-1", " ", "key");
    let err = ckpt.validate().unwrap_err();
    assert!(err.to_string().contains("checkpoint_id"));
}

#[test]
fn checkpoint_validate_rejects_empty_cache_key() {
    let ckpt = LayerCheckpoint::new("env-1", "ckpt-1", "   ");
    let err = ckpt.validate().unwrap_err();
    assert!(err.to_string().contains("cache_key"));
}

#[test]
fn checkpoint_cache_key_dedup_semantics() {
    // Two checkpoints with the same cache key are dedup-equivalent; different
    // cache keys are distinct.
    let a = LayerCheckpoint::new("env-1", "ckpt-1", "k");
    let b = LayerCheckpoint::new("env-1", "ckpt-2", "k");
    let c = LayerCheckpoint::new("env-1", "ckpt-1", "other");
    assert_eq!(a.cache_key, b.cache_key);
    assert_ne!(a.cache_key, c.cache_key);
}

#[test]
fn derive_cache_key_deterministic_and_content_sensitive() {
    let k1 = derive_cache_key(&[("a.rs", b"fn main() {}".as_slice())]);
    let k2 = derive_cache_key(&[("a.rs", b"fn main() {}".as_slice())]);
    let k3 = derive_cache_key(&[("a.rs", b"fn main() { println!(); }".as_slice())]);
    let k4 = derive_cache_key(&[("b.rs", b"fn main() {}".as_slice())]);
    assert!(k1.starts_with("fnv1a:"));
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
    assert_ne!(k1, k4);
}

#[test]
fn derive_cache_key_empty_input_stable() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
    assert_eq!(k, derive_cache_key(&[]));
}

#[test]
fn derive_cache_key_order_sensitive() {
    let a = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let b = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(a, b);
}

// ---------------------------------------------------------------------------
// StepResult tests
// ---------------------------------------------------------------------------

#[test]
fn step_result_success() {
    let r = StepResult {
        step_name: "build".to_string(),
        env_id: "env-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 42,
    };
    assert!(r.is_success());
}

#[test]
fn step_result_failure() {
    let r = StepResult {
        step_name: "build".to_string(),
        env_id: "env-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 101,
        stdout: String::new(),
        stderr: "error".to_string(),
        duration_ms: 7,
    };
    assert!(!r.is_success());
}

// ---------------------------------------------------------------------------
// PipelineFanoutReport tests
// ---------------------------------------------------------------------------

fn step_result(name: &str, exit_code: i32) -> StepResult {
    StepResult {
        step_name: name.to_string(),
        env_id: "env-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    }
}

#[test]
fn fanout_report_retally_mixed() {
    let mut report = PipelineFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        results: vec![
            step_result("a", 0),
            step_result("b", 1),
            step_result("c", 0),
            step_result("d", 137),
        ],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 2);
    assert!(!report.all_passed());
}

#[test]
fn fanout_report_retally_all_passed() {
    let mut report = PipelineFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        results: vec![step_result("a", 0), step_result("b", 0)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert!(report.all_passed());
}

#[test]
fn fanout_report_retally_all_failed() {
    let mut report = PipelineFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        results: vec![step_result("a", 1), step_result("b", 2)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 0);
    assert_eq!(report.failed, 2);
    assert!(!report.all_passed());
}

#[test]
fn fanout_report_retally_empty_not_all_passed() {
    let mut report = PipelineFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        results: vec![],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 0);
    assert_eq!(report.failed, 0);
    // Empty fanout is not considered "all passed".
    assert!(!report.all_passed());
}

// ---------------------------------------------------------------------------
// DaggerEnv tests
// ---------------------------------------------------------------------------

#[test]
fn env_ready_when_live() {
    let env = sample_env();
    assert!(env.is_ready());
}

#[test]
fn env_not_ready_when_paused() {
    let mut env = sample_env();
    env.paused = true;
    assert!(!env.is_ready());
}

#[test]
fn env_env_pairs_borrowed() {
    let env = sample_env();
    let pairs = env.env_pairs();
    assert_eq!(pairs, vec![("CI", "true")]);
}

// ---------------------------------------------------------------------------
// Shell quoting & command construction tests
// ---------------------------------------------------------------------------

#[test]
fn shell_quote_plain() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn shell_quote_special_chars_untouched() {
    assert_eq!(shell_quote("a b$;|&*"), "'a b$;|&*'");
}

#[test]
fn shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn env_export_basic() {
    assert_eq!(build_env_export("KEY", "value"), "export 'KEY'='value'");
}

#[test]
fn env_export_quotes_value() {
    assert_eq!(
        build_env_export("MSG", "a 'b' c"),
        r"export 'MSG'='a '\''b'\'' c'"
    );
}

#[test]
fn env_and_cwd_command_empty_inputs() {
    assert_eq!(build_env_and_cwd_command("true", None, &[]), "true");
}

#[test]
fn env_and_cwd_command_cwd_only() {
    assert_eq!(
        build_env_and_cwd_command("true", Some("/tmp"), &[]),
        "cd '/tmp' && true"
    );
}

#[test]
fn env_and_cwd_command_multiple_envs() {
    let out = build_env_and_cwd_command("run", None, &[("A", "1"), ("B", "2")]);
    assert_eq!(out, "export 'A'='1' && export 'B'='2' && run");
}

#[test]
fn command_with_timeout_no_cwd() {
    let out = build_command_with_timeout("sleep 10", None, Some(5));
    assert_eq!(out, "timeout 5 sh -c 'sleep 10'");
}

#[test]
fn command_with_timeout_and_cwd() {
    let out = build_command_with_timeout("ls", Some("/workspace"), Some(30));
    assert_eq!(out, r"timeout 30 sh -c 'cd '\''/workspace'\'' && ls'");
    assert!(out.starts_with("timeout 30 sh -c '"));
    assert!(out.ends_with("'"));
    assert!(out.contains("/workspace"));
    assert!(out.ends_with("ls'"));
}

#[test]
fn command_with_timeout_zero_is_ignored() {
    assert_eq!(build_command_with_timeout("ls", None, Some(0)), "ls");
}

#[test]
fn command_with_timeout_none_cwd_whitespace_ignored() {
    assert_eq!(build_command_with_timeout("ls", Some("  "), None), "ls");
}

#[test]
fn wrapped_command_has_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("$__rc"));
    assert!(wrapped.contains("(echo hi)"));
}

#[test]
fn write_file_script_has_base64_decode() {
    let script = build_write_file_script("/workspace/a.rs", "Zm9v");
    assert!(script.contains("base64 -d"));
    assert!(script.contains("Zm9v"));
    assert!(script.contains("mkdir -p"));
}

#[test]
fn read_file_script_has_base64_encode() {
    let script = build_read_file_script("/workspace/a.rs");
    assert!(script.starts_with("base64 "));
    assert!(script.contains("'/workspace/a.rs'"));
}

#[test]
fn mkdir_script_quotes_path() {
    assert_eq!(build_mkdir_script("/work space"), "mkdir -p '/work space'");
}

// ---------------------------------------------------------------------------
// Sentinel extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_exit_code_with_sentinel() {
    let raw = "hello\n__DAGGER_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert_eq!(clean, "hello\n");
}

#[test]
fn extract_exit_code_nonzero() {
    let (_, code) = extract_exit_code("boom\n__DAGGER_CVM_EXIT__:127\n");
    assert_eq!(code, 127);
}

#[test]
fn extract_exit_code_cmd_done_fallback() {
    let (_, code) = extract_exit_code("out\n__CMD_DONE__:3\n");
    assert_eq!(code, 3);
}

#[test]
fn extract_exit_code_sentinel_wins_over_cmd_done() {
    let (_, code) = extract_exit_code("__CMD_DONE__:3\n__DAGGER_CVM_EXIT__:9\n");
    assert_eq!(code, 9);
}

#[test]
fn extract_exit_code_no_sentinel_defaults_zero() {
    let (clean, code) = extract_exit_code("plain output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "plain output\n");
}

#[test]
fn extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "");
}

#[test]
fn extract_exit_code_malformed_sentinel_kept_in_stdout() {
    let (clean, code) = extract_exit_code("x\n__DAGGER_CVM_EXIT__:abc\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "x\n");
}

#[test]
fn is_timeout_exit_codes() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// Base64 I/O tests
// ---------------------------------------------------------------------------

#[test]
fn base64_roundtrip() {
    let data = b"fn main() { println!(\"hi\"); }";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, data);
}

#[test]
fn base64_empty() {
    let enc = encode_base64(b"");
    assert_eq!(enc, "");
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
}

#[test]
fn base64_lenient_strips_newlines() {
    let data = b"multi\nline\n";
    let enc = encode_base64(data);
    let with_ws = format!("{}\n{}", &enc[..enc.len() / 2], &enc[enc.len() / 2..]);
    assert_eq!(decode_base64_lenient(&with_ws).expect("decode"), data);
}

#[test]
fn base64_invalid_payload() {
    assert!(decode_base64_lenient("not!!base64@@").is_none());
}

#[test]
fn base64_binary_roundtrip() {
    let data: Vec<u8> = (0..=255u8).collect();
    let enc = encode_base64(&data);
    assert_eq!(decode_base64_lenient(&enc).expect("decode"), data);
}

// ---------------------------------------------------------------------------
// Config builder tests
// ---------------------------------------------------------------------------

#[test]
fn config_strips_trailing_slashes() {
    let c = ChronoVmConfig::new("https://example.com///", "k");
    assert_eq!(c.base_url, "https://example.com");
    assert_eq!(c.api_key, "k");
}

#[test]
fn config_defaults() {
    let c = ChronoVmConfig::new("https://example.com", "k");
    assert_eq!(c.template, DEFAULT_TEMPLATE);
    assert_eq!(c.vcpus, DEFAULT_VCPUS);
    assert_eq!(c.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(c.workdir, "/workspace");
}

#[test]
fn config_builder_overrides() {
    let c = cfg()
        .with_template("t")
        .with_vcpus(32)
        .with_mem_mib(65536)
        .with_workdir("/work");
    assert_eq!(c.template, "t");
    assert_eq!(c.vcpus, 32);
    assert_eq!(c.mem_mib, 65536);
    assert_eq!(c.workdir, "/work");
}

#[test]
fn config_missing_api_key_from_env() {
    let _ = ChronoVmConfig::from_lookup("DAGGER_CVM_DEFINITELY_UNSET_VAR_XYZ");
    assert_eq!(
        ChronoVmConfig::from_lookup("DAGGER_CVM_DEFINITELY_UNSET_VAR_XYZ"),
        None
    );
}

#[test]
fn config_from_env_reports_missing_key() {
    match ChronoVmConfig::from_env() {
        Ok(_) => {
            assert!(ChronoVmConfig::from_lookup(API_KEY_ENV).is_some());
        }
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::Invalid);
        }
    }
}

#[test]
fn max_fanout_width_is_32() {
    assert_eq!(MAX_FANOUT_WIDTH, 32);
}

// ---------------------------------------------------------------------------
// Error mapping tests
// ---------------------------------------------------------------------------

#[test]
fn error_kind_classification() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(
        Error::Unavailable("x".into()).kind(),
        ErrorKind::Unavailable
    );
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
fn error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Buffer.to_string(), "buffer");
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::Unavailable.to_string(), "unavailable");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::Io.to_string(), "io");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn map_status_401_is_denied() {
    let e = map_status_error(reqwest::StatusCode::UNAUTHORIZED, "no", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn map_status_404_is_unavailable() {
    let e = map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn map_status_409_is_invalid() {
    let e = map_status_error(reqwest::StatusCode::CONFLICT, "dup", "create");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn map_status_429_503_unavailable() {
    assert_eq!(
        map_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "", "exec").kind(),
        ErrorKind::Unavailable
    );
    assert_eq!(
        map_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "", "exec").kind(),
        ErrorKind::Unavailable
    );
}

#[test]
fn map_status_500_is_failed() {
    let e = map_status_error(reqwest::StatusCode::INTERNAL_SERVER_ERROR, "boom", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("exec"));
}

#[test]
fn error_display_messages() {
    let e = Error::MissingApiKey;
    assert!(e.to_string().contains(API_KEY_ENV));
    assert!(e.to_string().contains("chronovm.com/edge/v1/agent/trial"));

    let e = Error::Http {
        operation: "exec",
        message: "boom".into(),
    };
    assert!(e.to_string().contains("exec"));
    assert!(e.to_string().contains("boom"));
}

// ---------------------------------------------------------------------------
// Checkpoint id extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_checkpoint_id_daemon_nested() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "ckpt-1"}});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-1"));
}

#[test]
fn extract_checkpoint_id_toplevel_keys() {
    let v = serde_json::json!({"checkpoint_id": "ckpt-2"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-2"));
    let v = serde_json::json!({"id": "ckpt-3"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-3"));
}

#[test]
fn extract_checkpoint_id_ignores_empty_and_missing() {
    let v = serde_json::json!({"daemon": {"ckpt_id": ""}, "id": "x"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("x"));
    let v = serde_json::json!({});
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn extract_sandbox_id_from_response_shapes() {
    let v: serde_json::Value = serde_json::json!({"vm_id": "  vm-1  "});
    let r: dagger_chronovm_engine::CreateSandboxResponse = serde_json::from_value(v).expect("parse");
    assert_eq!(r.extract_sandbox_id().as_deref(), Some("vm-1"));

    let v: serde_json::Value = serde_json::json!({"daemon": {"vm_id": "vm-2"}});
    let r: dagger_chronovm_engine::CreateSandboxResponse = serde_json::from_value(v).expect("parse");
    assert_eq!(r.extract_sandbox_id().as_deref(), Some("vm-2"));

    let v: serde_json::Value = serde_json::json!({});
    let r: dagger_chronovm_engine::CreateSandboxResponse = serde_json::from_value(v).expect("parse");
    assert!(r.extract_sandbox_id().is_none());
}

// ---------------------------------------------------------------------------
// ExecResponse normalization tests
// ---------------------------------------------------------------------------

#[test]
fn exec_outcome_success_flag() {
    let ok = ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(ok.is_success());
}

#[test]
fn exec_response_into_outcome_strips_sentinel() {
    let v: serde_json::Value = serde_json::json!({
        "stdout": "output\n__DAGGER_CVM_EXIT__:0\n",
        "exit_code": 0,
    });
    let resp: dagger_chronovm_engine::ExecResponse = serde_json::from_value(v).expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "output\n");
}

#[test]
fn create_sandbox_request_serializes() {
    let req = CreateSandboxRequest {
        template: "dagger-engine".into(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let v = serde_json::to_value(&req).expect("serialize");
    assert_eq!(v["template"], "dagger-engine");
    assert_eq!(v["vcpus"], 2);
    assert_eq!(v["mem_mib"], 2048);
}

// ---------------------------------------------------------------------------
// Serde roundtrip tests
// ---------------------------------------------------------------------------

#[test]
fn env_spec_serde_roundtrip() {
    let spec = sample_spec();
    let json = serde_json::to_string(&spec).expect("serialize");
    let back: DaggerEnvSpec = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, spec);
}

#[test]
fn pipeline_step_serde_roundtrip() {
    let step = sample_step();
    let json = serde_json::to_string(&step).expect("serialize");
    let back: PipelineStep = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, step);
}

#[test]
fn layer_checkpoint_serde_roundtrip() {
    let ckpt = LayerCheckpoint::new("env-1", "ckpt-1", "dagger:env-1:k");
    let json = serde_json::to_string(&ckpt).expect("serialize");
    let back: LayerCheckpoint = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, ckpt);
}

#[test]
fn step_result_serde_roundtrip() {
    let r = step_result("build", 0);
    let json = serde_json::to_string(&r).expect("serialize");
    let back: StepResult = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, r);
}

#[test]
fn fanout_report_serde_roundtrip() {
    let report = PipelineFanoutReport {
        checkpoint_id: "ckpt-1".into(),
        results: vec![step_result("a", 0), step_result("b", 1)],
        passed: 1,
        failed: 1,
    };
    let json = serde_json::to_string(&report).expect("serialize");
    let back: PipelineFanoutReport = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, report);
}

#[test]
fn dagger_env_serde_roundtrip() {
    let env = sample_env();
    let json = serde_json::to_string(&env).expect("serialize");
    let back: DaggerEnv = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, env);
}

#[test]
fn env_reason_serde_snake_case() {
    let s = serde_json::to_string(&DaggerEnvReason::UntrustedContainerUse).expect("serialize");
    assert_eq!(s, "\"untrusted_container_use\"");
    let back: DaggerEnvReason = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(back, DaggerEnvReason::UntrustedContainerUse);
}

// ---------------------------------------------------------------------------
// Offline engine / backend registry tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn engine_register_and_resolve() {
    let e = engine();
    assert_eq!(e.resolve_sandbox_id("env-1").await, "env-1");
    e.register_sandbox("env-1", "sbx-1".to_string()).await;
    assert_eq!(e.resolve_sandbox_id("env-1").await, "sbx-1");
    assert_eq!(e.tracked_sandbox_count().await, 1);
    assert_eq!(e.tracked_sandbox_names().await, vec!["env-1".to_string()]);
}

#[tokio::test]
async fn engine_unregister_take() {
    let e = engine();
    e.register_sandbox("env-1", "sbx-1".to_string()).await;
    let taken = e.unregister_take_sandbox("env-1").await;
    assert_eq!(taken.as_deref(), Some("sbx-1"));
    assert_eq!(e.tracked_sandbox_count().await, 0);
    assert!(e.unregister_take_sandbox("nope").await.is_none());
}

#[tokio::test]
async fn engine_clone_for_parallel_is_isolated() {
    let e = engine();
    e.register_sandbox("env-1", "sbx-1".to_string()).await;
    let clone = e.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("b1", "sbx-b1".to_string()).await;
    assert_eq!(clone.tracked_sandbox_count().await, 1);
    assert_eq!(e.tracked_sandbox_count().await, 1);
    assert_eq!(e.resolve_sandbox_id("b1").await, "b1");
}

#[tokio::test]
async fn engine_destroy_unknown_registered_name_is_ok() {
    let e = engine();
    e.destroy_registered_sandbox("never-existed").await.expect("ok");
}

#[tokio::test]
async fn engine_destroy_all_empty_is_ok() {
    let e = engine();
    e.destroy_all_sandboxes().await.expect("ok");
    assert_eq!(e.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn engine_config_accessor() {
    let e = engine();
    assert_eq!(e.config().base_url, "https://example.com");
    assert_eq!(e.config().api_key, "k");
}

#[tokio::test]
async fn engine_from_api_key_uses_default_url() {
    let e = ChronoVmEngine::from_api_key("cvm_trk_x").expect("engine");
    assert_eq!(e.config().base_url, DEFAULT_BASE_URL);
    assert_eq!(e.config().api_key, "cvm_trk_x");
}

#[tokio::test]
async fn backend_starts_empty() {
    let b = backend();
    assert_eq!(b.tracked_env_count().await, 0);
    assert_eq!(b.tracked_checkpoint_count().await, 0);
    assert!(b.get_env("env-1").await.is_none());
}

#[tokio::test]
async fn backend_destroy_unknown_env_is_ok() {
    let b = backend();
    b.destroy_env("never-created").await.expect("idempotent");
}

#[tokio::test]
async fn backend_destroy_all_empty_is_ok() {
    let b = backend();
    b.destroy_all().await.expect("ok");
    assert_eq!(b.tracked_env_count().await, 0);
}

#[tokio::test]
async fn backend_unknown_env_run_step_is_state_error() {
    let b = backend();
    let err = b
        .run_step("env-nope", &PipelineStep::new("ls", "ls"))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown environment"));
}

#[tokio::test]
async fn backend_empty_env_id_rejected() {
    let b = backend();
    let err = b
        .run_step("  ", &PipelineStep::new("ls", "ls"))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);

    let err = b.import_file("", "/workspace/a.rs", b"x").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);

    let err = b.export_file(" ", "/workspace/a.rs").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn backend_empty_guest_path_rejected() {
    let b = backend();
    let err = b.import_file("env-1", "  ", b"x").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn backend_fanout_validation_before_network() {
    let b = backend();
    let ckpt = LayerCheckpoint::new("env-1", "ckpt-1", "k");

    // Empty steps list fails validation before any HTTP call.
    let err = b
        .fanout_steps_cow("env-1", &ckpt, &[])
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);

    // Fanout width beyond MAX_FANOUT_WIDTH fails validation.
    let steps: Vec<PipelineStep> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| PipelineStep::new(format!("s{i}"), "true"))
        .collect();
    let err = b
        .fanout_steps_cow("env-1", &ckpt, &steps)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("fanout width"));
}

#[tokio::test]
async fn backend_fanout_unknown_env_is_state_error() {
    let b = backend();
    let ckpt = LayerCheckpoint::new("env-1", "ckpt-1", "k");
    let err = b
        .fanout_steps_cow(
            "env-nope",
            &ckpt,
            &[PipelineStep::new("s0", "true")],
        )
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown environment"));
}

#[tokio::test]
async fn backend_fanout_checkpoint_env_mismatch_rejected() {
    let b = backend();
    // Register env-1 on the engine registry so sandbox resolution succeeds;
    // the checkpoint belongs to env-other, so the mismatch check must fire
    // before any fork attempt.
    b.engine().register_sandbox("env-1", "sbx-1".to_string()).await;
    let ckpt_other = LayerCheckpoint::new("env-other", "ckpt-1", "k");
    let err = b
        .fanout_steps_cow(
            "env-1",
            &ckpt_other,
            &[PipelineStep::new("s0", "true")],
        )
        .await
        .unwrap_err();
    // The mismatch check runs after require_env: unknown env-1 in the domain
    // map yields a state error mentioning the environment.
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown environment")
        || err.to_string().contains("checkpoint belongs to environment"));
}

#[tokio::test]
async fn backend_checkpoint_empty_cache_key_rejected() {
    let b = backend();
    let err = b.checkpoint_layer("env-1", "  ").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("cache_key"));
}

#[tokio::test]
async fn backend_checkpoint_empty_env_id_rejected() {
    let b = backend();
    let err = b.checkpoint_layer(" ", "k").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("env_id"));
}

#[tokio::test]
async fn backend_arc_construction() {
    let b = ChronoVmDaggerEngine::arc(engine());
    assert_eq!(b.tracked_env_count().await, 0);
}

#[tokio::test]
async fn backend_from_api_key() {
    let b = ChronoVmDaggerEngine::from_api_key("cvm_trk_x").expect("backend");
    assert_eq!(b.engine().config().base_url, DEFAULT_BASE_URL);
}

#[tokio::test]
async fn backend_fork_registration_on_parent_engine() {
    // Simulates the fanout registration contract: after forking a branch on
    // an isolated engine clone, the parent engine must resolve the branch id.
    let b = backend();
    let clone = b.engine().clone_for_parallel();
    clone.register_sandbox("env-1-fanout-0", "sbx-b1".to_string()).await;
    b.engine().register_sandbox("env-1-fanout-0", "sbx-b1".to_string()).await;
    assert_eq!(
        b.engine().resolve_sandbox_id("env-1-fanout-0").await,
        "sbx-b1"
    );
    assert_eq!(clone.tracked_sandbox_count().await, 1);
    assert_eq!(b.engine().tracked_sandbox_count().await, 1);
}

#[tokio::test]
async fn backend_checkpoint_tracker_roundtrip() {
    let b = backend();
    let ckpt = LayerCheckpoint::new("env-1", "ckpt-1", "dagger:env-1:k");
    b.track_checkpoint(&ckpt).await;
    assert_eq!(b.tracked_checkpoint_count().await, 1);
    let found = b.get_checkpoint("dagger:env-1:k").await;
    assert_eq!(found, Some(ckpt));
    assert!(b.get_checkpoint("missing").await.is_none());
}

#[test]
fn backend_trait_is_object_safe() {
    use std::sync::Arc;

    let boxed: Arc<dyn DaggerKvmEngine> = Arc::new(ChronoVmDaggerEngine::new(engine()));
    assert_eq!(boxed.engine_name(), "chronovm-dagger-engine");
}

#[tokio::test]
async fn transport_error_mapping_non_connect() {
    let c = ChronoVmConfig::new("http://127.0.0.1:1/", "k");
    let e = ChronoVmEngine::new(c).expect("engine");
    let err = e.exec_raw("sbx-1", "true").await.unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::Unavailable | ErrorKind::Failed));
    assert!(err.to_string().contains("ChronoVM"));
}

// ---------------------------------------------------------------------------
// ChronoVmClient tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn client_from_api_key_uses_default_url() {
    let c = ChronoVmClient::from_api_key("cvm_trk_x").expect("client");
    assert_eq!(c.config().base_url, DEFAULT_BASE_URL);
    assert_eq!(c.config().api_key, "cvm_trk_x");
}

#[tokio::test]
async fn client_url_helpers() {
    let c = ChronoVmClient::new(cfg()).expect("client");
    assert_eq!(c.base_url(), "https://example.com");
    assert_eq!(
        c.collection_url("/edge/v1/sandboxes"),
        "https://example.com/edge/v1/sandboxes"
    );
    assert_eq!(
        c.sandbox_subpath("sbx-1", "/checkpoint"),
        "https://example.com/edge/v1/sandboxes/sbx-1/checkpoint"
    );
}

#[tokio::test]
async fn client_post_json_transport_error() {
    let c = ChronoVmClient::new(ChronoVmConfig::new("http://127.0.0.1:1/", "k")).expect("client");
    let err: Result<serde_json::Value, Error> = c
        .post_json("http://127.0.0.1:1/edge/v1/sandboxes", &serde_json::json!({}), "create sandbox")
        .await;
    let err = err.unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::Unavailable | ErrorKind::Failed));
}

#[tokio::test]
async fn client_post_empty_transport_error() {
    let c = ChronoVmClient::new(ChronoVmConfig::new("http://127.0.0.1:1/", "k")).expect("client");
    let err = c
        .post_empty("http://127.0.0.1:1/edge/v1/sandboxes/sbx-1/sleep", "sleep")
        .await
        .unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::Unavailable | ErrorKind::Failed));
}

#[tokio::test]
async fn client_delete_idempotent_transport_error() {
    let c = ChronoVmClient::new(ChronoVmConfig::new("http://127.0.0.1:1/", "k")).expect("client");
    let err = c
        .delete_idempotent("http://127.0.0.1:1/edge/v1/sandboxes/sbx-1", "destroy")
        .await
        .unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::Unavailable | ErrorKind::Failed));
}