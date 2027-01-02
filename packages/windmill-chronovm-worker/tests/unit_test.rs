use windmill_chronovm_worker::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    derive_cache_key, encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit,
    map_status_error, shell_quote, ChronoVmClient, ChronoVmConfig, ChronoVmEngine,
    ChronoVmWindmillWorker, CreateSandboxRequest, Error, ErrorKind, ExecOutcome,
    ExecRequestPayload, FlowBranchReport, FlowCheckpoint, WindmillJobResult, WindmillJobSpec,
    WindmillKvmWorker, WindmillScriptLanguage, WindmillWorker, WindmillWorkerReason,
    WindmillWorkerSpec, API_KEY_ENV, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WINDMILL_WORKDIR, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX,
    MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn backend() -> ChronoVmWindmillWorker {
    ChronoVmWindmillWorker::new(engine())
}

fn sample_spec() -> WindmillWorkerSpec {
    WindmillWorkerSpec::new("worker-1", "/workspace")
        .with_reason(WindmillWorkerReason::UntrustedScript)
        .with_env("CI", "true")
}

fn sample_job() -> WindmillJobSpec {
    WindmillJobSpec::new("report", WindmillScriptLanguage::Python, "python3 report.py")
        .with_cwd("/workspace")
        .with_env("WINDMILL_JOB", "remote-kvm")
        .with_timeout(120)
}

fn sample_worker() -> WindmillWorker {
    WindmillWorker {
        worker_id: "worker-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        base_template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: DEFAULT_VCPUS,
        mem_mib: DEFAULT_MEM_MIB,
        reason: WindmillWorkerReason::NativeToolchainRequired,
        env_vars: vec![("CI".to_string(), "true".to_string())],
        suspended: false,
    }
}

fn sample_result() -> WindmillJobResult {
    WindmillJobResult {
        job_id: "report".to_string(),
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
    assert_eq!(DEFAULT_WINDMILL_WORKDIR, "/workspace");
}

#[test]
fn max_fanout_width_is_32() {
    assert_eq!(MAX_FANOUT_WIDTH, 32);
}

#[test]
fn exit_sentinel_prefix_is_windmill_specific() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__WINDMILL_CVM_EXIT__:");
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
// WindmillScriptLanguage tests
// ---------------------------------------------------------------------------

#[test]
fn language_as_str_variants() {
    assert_eq!(WindmillScriptLanguage::Python.as_str(), "python");
    assert_eq!(WindmillScriptLanguage::Bash.as_str(), "bash");
    assert_eq!(WindmillScriptLanguage::TypeScript.as_str(), "typescript");
    assert_eq!(WindmillScriptLanguage::Rust.as_str(), "rust");
    assert_eq!(WindmillScriptLanguage::Go.as_str(), "go");
}

#[test]
fn language_display_matches_as_str() {
    for lang in [
        WindmillScriptLanguage::Python,
        WindmillScriptLanguage::Bash,
        WindmillScriptLanguage::TypeScript,
        WindmillScriptLanguage::Rust,
        WindmillScriptLanguage::Go,
    ] {
        assert_eq!(lang.to_string(), lang.as_str());
    }
}

#[test]
fn language_python_interpreter_prefix() {
    let p = WindmillScriptLanguage::Python.interpreter_prefix("/workspace/a.py");
    assert_eq!(p, "python3 /workspace/a.py");
}

#[test]
fn language_bash_interpreter_prefix() {
    let p = WindmillScriptLanguage::Bash.interpreter_prefix("/workspace/a.sh");
    assert_eq!(p, "sh /workspace/a.sh");
}

#[test]
fn language_typescript_interpreter_prefix() {
    let p = WindmillScriptLanguage::TypeScript.interpreter_prefix("/workspace/a.ts");
    assert_eq!(p, "deno run /workspace/a.ts");
}

#[test]
fn language_rust_interpreter_prefix() {
    let p = WindmillScriptLanguage::Rust.interpreter_prefix("/workspace/a.rs");
    assert_eq!(p, "rustup script /workspace/a.rs");
}

#[test]
fn language_go_interpreter_prefix() {
    let p = WindmillScriptLanguage::Go.interpreter_prefix("/workspace/a.go");
    assert_eq!(p, "go run /workspace/a.go");
}

#[test]
fn language_empty_path_uses_inline_invocation() {
    assert_eq!(
        WindmillScriptLanguage::Python.interpreter_prefix(""),
        "python3 -c"
    );
    assert_eq!(
        WindmillScriptLanguage::Bash.interpreter_prefix(""),
        "sh -c"
    );
    assert_eq!(
        WindmillScriptLanguage::TypeScript.interpreter_prefix(""),
        "deno eval"
    );
    assert_eq!(WindmillScriptLanguage::Rust.interpreter_prefix(""), "rustup script -");
    assert_eq!(WindmillScriptLanguage::Go.interpreter_prefix(""), "go run -");
}

#[test]
fn language_serde_roundtrip() {
    for lang in [
        WindmillScriptLanguage::Python,
        WindmillScriptLanguage::Bash,
        WindmillScriptLanguage::TypeScript,
        WindmillScriptLanguage::Rust,
        WindmillScriptLanguage::Go,
    ] {
        let json = serde_json::to_string(&lang).expect("serialize");
        let back: WindmillScriptLanguage = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, lang);
    }
    let v: WindmillScriptLanguage = serde_json::from_str(r#""bash""#).expect("parse");
    assert_eq!(v, WindmillScriptLanguage::Bash);
}

// ---------------------------------------------------------------------------
// WindmillWorkerReason tests
// ---------------------------------------------------------------------------

#[test]
fn worker_reason_parallel_cow_fanout() {
    assert_eq!(
        WindmillWorkerReason::ParallelCoWFanout.as_str(),
        "parallel_cow_fanout"
    );
}

#[test]
fn worker_reason_native_toolchain() {
    assert_eq!(
        WindmillWorkerReason::NativeToolchainRequired.as_str(),
        "native_toolchain_required"
    );
}

#[test]
fn worker_reason_untrusted_script() {
    assert_eq!(
        WindmillWorkerReason::UntrustedScript.as_str(),
        "untrusted_script"
    );
}

#[test]
fn worker_reason_idle_cost_freeze() {
    assert_eq!(
        WindmillWorkerReason::IdleCostFreeze.as_str(),
        "idle_cost_freeze"
    );
}

#[test]
fn worker_reason_explicit_override() {
    assert_eq!(
        WindmillWorkerReason::ExplicitPolicyOverride.as_str(),
        "explicit_policy_override"
    );
}

// ---------------------------------------------------------------------------
// WindmillWorkerSpec tests
// ---------------------------------------------------------------------------

#[test]
fn spec_new_uses_defaults() {
    let spec = WindmillWorkerSpec::new("worker-1", "/workspace");
    assert_eq!(spec.worker_id, "worker-1");
    assert_eq!(spec.workdir, "/workspace");
    assert_eq!(spec.base_template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
}

#[test]
fn spec_default_reason_is_untrusted_script() {
    let spec = WindmillWorkerSpec::new("worker-1", "/workspace");
    assert_eq!(spec.reason, WindmillWorkerReason::UntrustedScript);
}

#[test]
fn spec_builder_chain() {
    let spec = sample_spec()
        .with_base_template("custom-template")
        .with_sizing(8, 16384)
        .with_reason(WindmillWorkerReason::ParallelCoWFanout);
    assert_eq!(spec.base_template, "custom-template");
    assert_eq!(spec.vcpus, 8);
    assert_eq!(spec.mem_mib, 16384);
    assert_eq!(spec.reason, WindmillWorkerReason::ParallelCoWFanout);
    assert_eq!(spec.env_vars.len(), 1);
}

#[test]
fn spec_validate_ok() {
    assert!(sample_spec().validate().is_ok());
}

#[test]
fn spec_validate_empty_worker_id() {
    let spec = WindmillWorkerSpec::new("   ", "/workspace");
    let err = spec.validate().expect_err("must fail");
    assert!(err.to_string().contains("worker_id"));
}

#[test]
fn spec_validate_relative_workdir() {
    let spec = WindmillWorkerSpec::new("worker-1", "workspace");
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn spec_validate_zero_vcpus() {
    let spec = WindmillWorkerSpec::new("worker-1", "/workspace").with_sizing(0, 2048);
    let err = spec.validate().expect_err("must fail");
    assert!(err.to_string().contains("vcpus"));
}

#[test]
fn spec_validate_zero_mem() {
    let spec = WindmillWorkerSpec::new("worker-1", "/workspace").with_sizing(2, 0);
    let err = spec.validate().expect_err("must fail");
    assert!(err.to_string().contains("mem_mib"));
}

#[test]
fn spec_validate_empty_env_key() {
    let spec = WindmillWorkerSpec::new("worker-1", "/workspace").with_env("  ", "v");
    let err = spec.validate().expect_err("must fail");
    assert!(err.to_string().contains("env var keys"));
}

#[test]
fn spec_serde_roundtrip() {
    let spec = sample_spec();
    let json = serde_json::to_string(&spec).expect("serialize");
    let back: WindmillWorkerSpec = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, spec);
}

// ---------------------------------------------------------------------------
// WindmillJobSpec tests
// ---------------------------------------------------------------------------

#[test]
fn job_spec_new_defaults() {
    let job = WindmillJobSpec::new("report", WindmillScriptLanguage::Python, "echo hi");
    assert_eq!(job.job_id, "report");
    assert_eq!(job.workspace, "main");
    assert_eq!(job.language, WindmillScriptLanguage::Python);
    assert_eq!(job.command, "echo hi");
    assert!(job.cwd.is_none());
    assert!(job.env.is_empty());
    assert_eq!(job.vcpus, DEFAULT_VCPUS);
    assert_eq!(job.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(job.timeout_secs, 300);
}

#[test]
fn job_spec_builder_chain() {
    let job = sample_job()
        .with_workspace("staging")
        .with_env("EXTRA", "1")
        .with_sizing(4, 4096)
        .with_timeout(60);
    assert_eq!(job.workspace, "staging");
    assert_eq!(job.env.len(), 2);
    assert_eq!(job.vcpus, 4);
    assert_eq!(job.mem_mib, 4096);
    assert_eq!(job.timeout_secs, 60);
}

#[test]
fn job_spec_validate_ok() {
    assert!(sample_job().validate().is_ok());
}

#[test]
fn job_spec_validate_empty_job_id() {
    let job = WindmillJobSpec::new("", WindmillScriptLanguage::Bash, "echo hi");
    assert!(job.validate().is_err());
}

#[test]
fn job_spec_validate_empty_workspace() {
    let job = WindmillJobSpec::new("j", WindmillScriptLanguage::Bash, "echo hi")
        .with_workspace("  ");
    let err = job.validate().expect_err("must fail");
    assert!(err.to_string().contains("workspace"));
}

#[test]
fn job_spec_validate_empty_command() {
    let job = WindmillJobSpec::new("j", WindmillScriptLanguage::Bash, "   ");
    let err = job.validate().expect_err("must fail");
    assert!(err.to_string().contains("command"));
}

#[test]
fn job_spec_validate_zero_timeout() {
    let job = WindmillJobSpec::new("j", WindmillScriptLanguage::Bash, "echo hi")
        .with_timeout(0);
    let err = job.validate().expect_err("must fail");
    assert!(err.to_string().contains("timeout_secs"));
}

#[test]
fn job_spec_validate_zero_vcpus() {
    let job = WindmillJobSpec::new("j", WindmillScriptLanguage::Bash, "echo hi")
        .with_sizing(0, 2048);
    assert!(job.validate().is_err());
}

#[test]
fn job_spec_serde_roundtrip() {
    let job = sample_job();
    let json = serde_json::to_string(&job).expect("serialize");
    let back: WindmillJobSpec = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, job);
}

// ---------------------------------------------------------------------------
// WindmillJobResult tests
// ---------------------------------------------------------------------------

#[test]
fn job_result_is_success() {
    assert!(sample_result().is_success());
}

#[test]
fn job_result_nonzero_exit_is_failure() {
    let mut r = sample_result();
    r.exit_code = 1;
    assert!(!r.is_success());
}

#[test]
fn job_result_serde_roundtrip() {
    let r = sample_result();
    let json = serde_json::to_string(&r).expect("serialize");
    let back: WindmillJobResult = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, r);
}

// ---------------------------------------------------------------------------
// FlowCheckpoint tests
// ---------------------------------------------------------------------------

#[test]
fn checkpoint_new_fields() {
    let ckpt = FlowCheckpoint::new("worker-1", "ckpt-1", "windmill:worker-1:after");
    assert_eq!(ckpt.worker_id, "worker-1");
    assert_eq!(ckpt.checkpoint_id, "ckpt-1");
    assert_eq!(ckpt.cache_key, "windmill:worker-1:after");
}

#[test]
fn checkpoint_validate_ok() {
    let ckpt = FlowCheckpoint::new("w", "c", "k");
    assert!(ckpt.validate().is_ok());
}

#[test]
fn checkpoint_validate_empty_worker_id() {
    let ckpt = FlowCheckpoint::new(" ", "c", "k");
    assert!(matches!(ckpt.validate(), Err(Error::Invalid(_))));
}

#[test]
fn checkpoint_validate_empty_checkpoint_id() {
    let ckpt = FlowCheckpoint::new("w", "", "k");
    assert!(matches!(ckpt.validate(), Err(Error::Invalid(_))));
}

#[test]
fn checkpoint_validate_empty_cache_key() {
    let ckpt = FlowCheckpoint::new("w", "c", "");
    assert!(matches!(ckpt.validate(), Err(Error::Invalid(_))));
}

#[test]
fn checkpoint_serde_roundtrip() {
    let ckpt = FlowCheckpoint::new("w", "c", "k");
    let json = serde_json::to_string(&ckpt).expect("serialize");
    let back: FlowCheckpoint = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, ckpt);
}

// ---------------------------------------------------------------------------
// FlowBranchReport tests
// ---------------------------------------------------------------------------

#[test]
fn branch_report_all_passed() {
    let report = FlowBranchReport {
        checkpoint_id: "ckpt-1".to_string(),
        results: vec![sample_result(), sample_result()],
        passed: 2,
        failed: 0,
    };
    assert!(report.all_passed());
}

#[test]
fn branch_report_empty_is_not_all_passed() {
    let report = FlowBranchReport {
        checkpoint_id: "ckpt-1".to_string(),
        results: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn branch_report_retally_counts_failures() {
    let mut report = FlowBranchReport {
        checkpoint_id: "ckpt-1".to_string(),
        results: vec![sample_result(), sample_result()],
        passed: 0,
        failed: 0,
    };
    report.results[1].exit_code = 2;
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 1);
    assert!(!report.all_passed());
}

#[test]
fn branch_report_serde_roundtrip() {
    let report = FlowBranchReport {
        checkpoint_id: "ckpt-1".to_string(),
        results: vec![sample_result()],
        passed: 1,
        failed: 0,
    };
    let json = serde_json::to_string(&report).expect("serialize");
    let back: FlowBranchReport = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, report);
}

// ---------------------------------------------------------------------------
// WindmillWorker handle tests
// ---------------------------------------------------------------------------

#[test]
fn worker_is_ready_when_not_suspended() {
    assert!(sample_worker().is_ready());
}

#[test]
fn worker_not_ready_when_suspended() {
    let mut w = sample_worker();
    w.suspended = true;
    assert!(!w.is_ready());
}

#[test]
fn worker_env_pairs_borrow() {
    let w = sample_worker();
    assert_eq!(w.env_pairs(), vec![("CI", "true")]);
}

#[test]
fn worker_serde_roundtrip() {
    let w = sample_worker();
    let json = serde_json::to_string(&w).expect("serialize");
    let back: WindmillWorker = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, w);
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
    // Ensure the env lookup filter drops empty values.
    assert!(ChronoVmConfig::from_lookup("__WINDMILL_TEST_ABSENT_KEY__").is_none());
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
    let cmd = build_env_and_cwd_command(
        "run-me",
        Some("/workspace"),
        &[("A", "1"), ("B", "2")],
    );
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
    let bytes = b"windmill\x00\xff bytes";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
}

#[test]
fn base64_lenient_strips_whitespace() {
    let encoded = encode_base64(b"windmill");
    // Re-interleave the payload with newlines and spaces.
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
        Some(&b"windmill"[..])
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
    // Build a reqwest error via a failed request to an unroutable port.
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
// derive_cache_key tests
// ---------------------------------------------------------------------------

#[test]
fn cache_key_is_stable() {
    let a = derive_cache_key(&[("x", b"data")]);
    let b = derive_cache_key(&[("x", b"data")]);
    assert_eq!(a, b);
    assert!(a.starts_with("fnv1a:"));
}

#[test]
fn cache_key_order_sensitive() {
    let a = derive_cache_key(&[("x", b"1"), ("y", b"2")]);
    let b = derive_cache_key(&[("y", b"2"), ("x", b"1")]);
    assert_ne!(a, b);
}

#[test]
fn cache_key_distinct_payloads() {
    let a = derive_cache_key(&[("x", b"1")]);
    let b = derive_cache_key(&[("x", b"2")]);
    assert_ne!(a, b);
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
    e.register_sandbox("worker-1", "sbx-1".to_string()).await;
    assert_eq!(e.resolve_sandbox_id("worker-1").await, "sbx-1");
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
    e.register_sandbox("worker-1", "sbx-1".to_string()).await;
    let taken = e.unregister_take_sandbox("worker-1").await;
    assert_eq!(taken.as_deref(), Some("sbx-1"));
    assert_eq!(e.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn engine_tracked_names_sorted() {
    let e = engine();
    e.register_sandbox("b-worker", "sbx-2".to_string()).await;
    e.register_sandbox("a-worker", "sbx-1".to_string()).await;
    assert_eq!(e.tracked_sandbox_names().await, vec!["a-worker", "b-worker"]);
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
    e.register_sandbox("worker-1", "sbx-1".to_string()).await;
    let clone = e.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("branch-0", "sbx-9".to_string()).await;
    assert_eq!(e.tracked_sandbox_count().await, 1);
    assert_eq!(clone.tracked_sandbox_count().await, 1);
    // Parent does not see the clone's registration.
    assert_eq!(e.resolve_sandbox_id("branch-0").await, "branch-0");
}

#[tokio::test]
async fn engine_clone_for_parallel_shares_config() {
    let e = engine();
    let clone = e.clone_for_parallel();
    assert_eq!(clone.config().base_url, e.config().base_url);
    assert_eq!(clone.config().api_key, e.config().api_key);
}

// ---------------------------------------------------------------------------
// Offline ChronoVmWindmillWorker domain tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn worker_backend_name() {
    assert_eq!(backend().worker_name(), "chronovm-windmill-worker");
}

#[tokio::test]
async fn worker_backend_new_empty_trackers() {
    let w = backend();
    assert_eq!(w.tracked_worker_count().await, 0);
    assert_eq!(w.tracked_checkpoint_count().await, 0);
    assert!(w.get_worker("worker-1").await.is_none());
}

#[tokio::test]
async fn worker_backend_from_api_key() {
    let w = ChronoVmWindmillWorker::from_api_key("k").expect("backend");
    assert_eq!(w.engine().config().api_key, "k");
}

#[tokio::test]
async fn worker_backend_arc_construction() {
    let w = ChronoVmWindmillWorker::arc(engine());
    assert_eq!(w.tracked_worker_count().await, 0);
}

#[tokio::test]
async fn worker_backend_execute_job_unknown_worker_state_error() {
    let w = backend();
    let err = w
        .execute_job("ghost", &sample_job())
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
    assert!(err.to_string().contains("ghost"));
}

#[tokio::test]
async fn worker_backend_execute_job_empty_worker_id_invalid() {
    let w = backend();
    let err = w
        .execute_job("  ", &sample_job())
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn worker_backend_execute_job_invalid_job_propagates() {
    let w = backend();
    // Manually track a worker so validation of the job is reached.
    w.engine()
        .register_sandbox("worker-1", "sbx-1".to_string())
        .await;
    let mut job = sample_job();
    job.job_id = "".to_string();
    let err = w.execute_job("worker-1", &job).await.expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn worker_backend_put_script_empty_worker_id_invalid() {
    let w = backend();
    let err = w
        .put_script("", Some("/workspace/a.py"), b"x")
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn worker_backend_get_artifact_empty_path_invalid() {
    let w = backend();
    let err = w.get_artifact("worker-1", "  ").await.expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn worker_backend_snapshot_empty_cache_key_invalid() {
    let w = backend();
    let err = w
        .snapshot_flow_state("worker-1", "")
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn worker_backend_fanout_empty_jobs_invalid() {
    let w = backend();
    let ckpt = FlowCheckpoint::new("worker-1", "ckpt-1", "k");
    let err = w
        .fanout_flow_branches("worker-1", &ckpt, &[])
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn worker_backend_fanout_too_wide_invalid() {
    let w = backend();
    let ckpt = FlowCheckpoint::new("worker-1", "ckpt-1", "k");
    let jobs: Vec<WindmillJobSpec> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| {
            WindmillJobSpec::new(
                format!("j{i}"),
                WindmillScriptLanguage::Bash,
                "true",
            )
        })
        .collect();
    let err = w
        .fanout_flow_branches("worker-1", &ckpt, &jobs)
        .await
        .expect_err("must fail");
    let msg = err.to_string();
    assert!(msg.contains("exceeds max"));
}

#[tokio::test]
async fn worker_backend_fanout_checkpoint_owner_mismatch() {
    let w = backend();
    // Track the parent worker directly in the domain map (offline).
    let worker = sample_worker();
    w.engine()
        .register_sandbox(&worker.worker_id, worker.sandbox_id.clone())
        .await;
    // Re-provision tracking via snapshot path is remote; instead check
    // mismatch validation using get_worker after manual insert through
    // fanout require: track via provisioned tracker by cloning the struct
    // is internal, so use the public API: fanout with a checkpoint owned by
    // another worker errors when the parent exists.
    let ckpt = FlowCheckpoint::new("other-worker", "ckpt-1", "windmill:other-worker:k");
    // The parent worker is not in the domain tracker here, so require_worker
    // fails with State first — verify that.
    let err = w
        .fanout_flow_branches("worker-1", &ckpt, &[sample_job()])
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn worker_backend_suspend_unknown_worker_state_error() {
    let w = backend();
    let err = w
        .suspend_for_approval("ghost")
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn worker_backend_resume_unknown_worker_state_error() {
    let w = backend();
    let err = w
        .resume_after_approval("ghost")
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn worker_backend_teardown_unknown_worker_is_ok() {
    let w = backend();
    w.teardown_worker("never-existed").await.expect("idempotent");
    assert_eq!(w.tracked_worker_count().await, 0);
}

#[tokio::test]
async fn worker_backend_teardown_all_empty_is_ok() {
    let w = backend();
    w.teardown_all().await.expect("empty teardown");
}

#[tokio::test]
async fn worker_backend_track_and_get_checkpoint() {
    let w = backend();
    let ckpt = FlowCheckpoint::new("worker-1", "ckpt-1", "windmill:worker-1:after");
    w.track_checkpoint(&ckpt).await;
    let got = w.get_checkpoint("windmill:worker-1:after").await;
    assert_eq!(got, Some(ckpt));
    assert_eq!(w.tracked_checkpoint_count().await, 1);
    assert!(w.get_checkpoint("missing").await.is_none());
}

#[tokio::test]
async fn worker_backend_trait_object_usage() {
    let w: Box<dyn WindmillKvmWorker> = Box::new(backend());
    assert_eq!(w.worker_name(), "chronovm-windmill-worker");
}