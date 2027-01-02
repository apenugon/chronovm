//! Comprehensive unit tests for the Hyperfine ChronoVM benchmark crate.

use hyperfine_chronovm_bench::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_hyperfine_command, build_read_file_script, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, ChronoVmEngine, ChronoVmHyperfineBench, CreateSandboxRequest, Error, ErrorKind,
    ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL,
    DEFAULT_HYPERFINE_WORKDIR, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, HyperfineBenchOutcome, HyperfineBenchReason,
    HyperfineBenchSpec, HyperfineExportFormat, HyperfineFanoutReport, HyperfineKvmBench,
    HyperfineWorkspace, HyperfineWorkspaceSnapshot, HyperfineWorkspaceSpec, UNKNOWN_EXIT_CODE,
    WORKDIR_ENV,
};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

#[test]
fn t01_default_template_is_coding_agent() {
    assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
}

#[test]
fn t02_default_base_url() {
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
}

#[test]
fn t03_default_sizing() {
    assert_eq!(DEFAULT_VCPUS, 2);
    assert_eq!(DEFAULT_MEM_MIB, 2048);
    assert_eq!(DEFAULT_WORKDIR, "/workspace");
}

#[test]
fn t04_sentinel_constants() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__HYPERFINE_CVM_EXIT__:");
    assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
    assert_eq!(UNKNOWN_EXIT_CODE, 0);
}

#[test]
fn t05_max_fanout_width() {
    assert_eq!(MAX_FANOUT_WIDTH, 32);
}

#[test]
fn t06_env_var_names() {
    assert_eq!(API_KEY_ENV, "CHRONOVM_API_KEY");
    assert_eq!(BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(WORKDIR_ENV, "CHRONOVM_WORKDIR");
}

#[test]
fn t07_default_hyperfine_workdir() {
    assert_eq!(DEFAULT_HYPERFINE_WORKDIR, "/workspace");
}

// ---------------------------------------------------------------------------
// shell quoting
// ---------------------------------------------------------------------------

#[test]
fn t10_shell_quote_simple() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn t11_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn t12_shell_quote_spaces() {
    assert_eq!(shell_quote("a b c"), "'a b c'");
}

#[test]
fn t13_shell_quote_single_quote() {
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
}

#[test]
fn t14_shell_quote_dollar() {
    assert_eq!(shell_quote("$HOME"), "'$HOME'");
}

#[test]
fn t15_shell_quote_semicolons() {
    assert_eq!(shell_quote("a;rm -rf /"), "'a;rm -rf /'");
}

#[test]
fn t16_shell_quote_newline() {
    assert_eq!(shell_quote("a\nb"), "'a\nb'");
}

#[test]
fn t17_shell_quote_backtick() {
    assert_eq!(shell_quote("`whoami`"), "'`whoami`'");
}

#[test]
fn t18_build_env_export() {
    assert_eq!(build_env_export("FOO", "bar"), "export 'FOO'='bar'");
}

// ---------------------------------------------------------------------------
// build_env_and_cwd_command
// ---------------------------------------------------------------------------

#[test]
fn t20_env_cwd_command_no_cwd_no_env() {
    let cmd = build_env_and_cwd_command("hyperfine sleep 1", None, &[]);
    assert_eq!(cmd, "hyperfine sleep 1");
}

#[test]
fn t21_env_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("hyperfine sleep 1", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && hyperfine sleep 1");
}

#[test]
fn t22_env_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("hyperfine sleep 1", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && hyperfine sleep 1");
}

#[test]
fn t23_env_cwd_command_both() {
    let cmd =
        build_env_and_cwd_command("hyperfine sleep 1", Some("/workspace"), &[("CI", "true")]);
    assert_eq!(cmd, "cd '/workspace' && export 'CI'='true' && hyperfine sleep 1");
}

// ---------------------------------------------------------------------------
// build_command_with_timeout
// ---------------------------------------------------------------------------

#[test]
fn t30_command_with_timeout_none() {
    let cmd = build_command_with_timeout("hyperfine sleep 1", None, None);
    assert_eq!(cmd, "hyperfine sleep 1");
}

#[test]
fn t31_command_with_timeout_no_cwd() {
    let cmd = build_command_with_timeout("hyperfine sleep 1", None, Some(60));
    assert_eq!(cmd, "timeout 60 sh -c 'hyperfine sleep 1'");
}

#[test]
fn t32_command_with_timeout_with_cwd() {
    let cmd = build_command_with_timeout("hyperfine sleep 1", Some("/workspace"), Some(120));
    assert_eq!(
        cmd,
        "timeout 120 sh -c 'cd '\\''/workspace'\\'' && hyperfine sleep 1'"
    );
}

#[test]
fn t33_command_with_timeout_zero_secs() {
    let cmd = build_command_with_timeout("hyperfine sleep 1", None, Some(0));
    assert_eq!(cmd, "hyperfine sleep 1");
}

// ---------------------------------------------------------------------------
// build_wrapped_command
// ---------------------------------------------------------------------------

#[test]
fn t40_build_wrapped_command_contains_sentinel() {
    let cmd = build_wrapped_command("hyperfine sleep 1");
    assert!(cmd.contains(EXIT_SENTINEL_PREFIX));
    assert!(cmd.contains("__rc=$?"));
}

#[test]
fn t41_build_wrapped_command_wraps_parens() {
    let cmd = build_wrapped_command("echo hi");
    assert!(cmd.starts_with("(echo hi)"));
}

// ---------------------------------------------------------------------------
// build_mkdir_script / build_write_file_script / build_read_file_script
// ---------------------------------------------------------------------------

#[test]
fn t50_build_mkdir_script() {
    let cmd = build_mkdir_script("/workspace");
    assert_eq!(cmd, "mkdir -p '/workspace'");
}

#[test]
fn t51_build_write_file_script() {
    let cmd = build_write_file_script("/workspace/f.txt", "aGVsbG8=");
    assert!(cmd.contains("mkdir -p"));
    assert!(cmd.contains("base64 -d"));
    assert!(cmd.contains("aGVsbG8="));
}

#[test]
fn t52_build_read_file_script() {
    let cmd = build_read_file_script("/workspace/f.txt");
    assert_eq!(cmd, "base64 '/workspace/f.txt'");
}

// ---------------------------------------------------------------------------
// base64 encode/decode
// ---------------------------------------------------------------------------

#[test]
fn t60_encode_base64_simple() {
    assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
}

#[test]
fn t61_encode_base64_empty() {
    assert_eq!(encode_base64(b""), "");
}

#[test]
fn t62_decode_base64_lenient_simple() {
    let out = decode_base64_lenient("aGVsbG8=");
    assert_eq!(out, Some(b"hello".to_vec()));
}

#[test]
fn t63_decode_base64_lenient_whitespace() {
    let out = decode_base64_lenient("aGVs\nbG8=\n");
    assert_eq!(out, Some(b"hello".to_vec()));
}

#[test]
fn t64_decode_base64_lenient_empty() {
    let out = decode_base64_lenient("");
    assert_eq!(out, Some(Vec::new()));
}

#[test]
fn t65_decode_base64_lenient_invalid() {
    let out = decode_base64_lenient("not!base64!");
    assert_eq!(out, None);
}

#[test]
fn t66_base64_roundtrip() {
    let data = b"the quick brown fox";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc);
    assert_eq!(dec, Some(data.to_vec()));
}

// ---------------------------------------------------------------------------
// extract_exit_code
// ---------------------------------------------------------------------------

#[test]
fn t70_extract_exit_code_no_sentinel() {
    let (clean, code) = extract_exit_code("hello\nworld\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert!(clean.contains("hello"));
}

#[test]
fn t71_extract_exit_code_with_sentinel() {
    let (clean, code) = extract_exit_code("hello\n__HYPERFINE_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
    assert!(clean.contains("hello"));
}

#[test]
fn t72_extract_exit_code_cmd_done_only() {
    let (clean, code) = extract_exit_code("__CMD_DONE__:7\n");
    assert_eq!(code, 7);
    assert!(!clean.contains(CMD_DONE_PREFIX));
}

#[test]
fn t73_extract_exit_code_prefers_hyperfine_sentinel() {
    let (clean, code) = extract_exit_code("__CMD_DONE__:7\n__HYPERFINE_CVM_EXIT__:0\n");
    assert_eq!(code, 0);
    assert!(!clean.contains(CMD_DONE_PREFIX));
    assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
}

#[test]
fn t74_extract_exit_code_all_stripped() {
    let (clean, code) = extract_exit_code("__HYPERFINE_CVM_EXIT__:0\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

// ---------------------------------------------------------------------------
// is_timeout_exit
// ---------------------------------------------------------------------------

#[test]
fn t80_is_timeout_exit_124() {
    assert!(is_timeout_exit(124));
}

#[test]
fn t81_is_timeout_exit_137() {
    assert!(is_timeout_exit(137));
}

#[test]
fn t82_is_timeout_exit_0_false() {
    assert!(!is_timeout_exit(0));
}

#[test]
fn t83_is_timeout_exit_other() {
    assert!(!is_timeout_exit(42));
}

// ---------------------------------------------------------------------------
// extract_checkpoint_id
// ---------------------------------------------------------------------------

#[test]
fn t90_extract_checkpoint_id_top_level() {
    let v = serde_json::json!({"ckpt_id": "abc123"});
    assert_eq!(extract_checkpoint_id(&v), Some("abc123".to_string()));
}

#[test]
fn t91_extract_checkpoint_id_nested() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "xyz"}});
    assert_eq!(extract_checkpoint_id(&v), Some("xyz".to_string()));
}

#[test]
fn t92_extract_checkpoint_id_missing() {
    let v = serde_json::json!({"foo": "bar"});
    assert_eq!(extract_checkpoint_id(&v), None);
}

#[test]
fn t93_extract_checkpoint_id_empty_string() {
    let v = serde_json::json!({"ckpt_id": ""});
    assert_eq!(extract_checkpoint_id(&v), None);
}

// ---------------------------------------------------------------------------
// map_status_error / map_transport_error
// ---------------------------------------------------------------------------

#[test]
fn t100_map_status_error_401_denied() {
    let e = map_status_error(reqwest::StatusCode::from_u16(401).unwrap(), "nope", "exec");
    assert!(matches!(e, Error::Denied(_)));
}

#[test]
fn t101_map_status_error_404_unavailable() {
    let e = map_status_error(reqwest::StatusCode::from_u16(404).unwrap(), "gone", "exec");
    assert!(matches!(e, Error::Unavailable(_)));
}

#[test]
fn t102_map_status_error_429_unavailable() {
    let e = map_status_error(reqwest::StatusCode::from_u16(429).unwrap(), "slow", "exec");
    assert!(matches!(e, Error::Unavailable(_)));
}

#[test]
fn t103_map_status_error_500_http() {
    let e = map_status_error(reqwest::StatusCode::from_u16(500).unwrap(), "boom", "exec");
    assert!(matches!(e, Error::Http { .. }));
}

// ---------------------------------------------------------------------------
// HyperfineBenchReason
// ---------------------------------------------------------------------------

#[test]
fn t110_bench_reason_all_variants() {
    assert_eq!(HyperfineBenchReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(HyperfineBenchReason::UntrustedContributors.as_str(), "untrusted_contributors");
    assert_eq!(HyperfineBenchReason::TimingIsolationRequired.as_str(), "timing_isolation_required");
    assert_eq!(HyperfineBenchReason::PlatformIsolationRequired.as_str(), "platform_isolation_required");
    assert_eq!(HyperfineBenchReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(HyperfineBenchReason::ExplicitPolicyOverride.as_str(), "explicit_policy_override");
}

// ---------------------------------------------------------------------------
// HyperfineExportFormat
// ---------------------------------------------------------------------------

#[test]
fn t120_export_format_as_str() {
    assert_eq!(HyperfineExportFormat::Json.as_str(), "json");
    assert_eq!(HyperfineExportFormat::Markdown.as_str(), "markdown");
    assert_eq!(HyperfineExportFormat::Csv.as_str(), "csv");
}

#[test]
fn t121_export_format_cli_flag() {
    assert_eq!(HyperfineExportFormat::Json.cli_flag(), "--export-json");
    assert_eq!(HyperfineExportFormat::Markdown.cli_flag(), "--export-markdown");
    assert_eq!(HyperfineExportFormat::Csv.cli_flag(), "--export-csv");
}

#[test]
fn t122_export_format_default_is_json() {
    assert_eq!(HyperfineExportFormat::default(), HyperfineExportFormat::Json);
}

#[test]
fn t123_export_format_default_file_names() {
    assert_eq!(HyperfineExportFormat::Json.default_file_name(), "hyperfine-results.json");
    assert_eq!(HyperfineExportFormat::Markdown.default_file_name(), "hyperfine-results.md");
    assert_eq!(HyperfineExportFormat::Csv.default_file_name(), "hyperfine-results.csv");
}

// ---------------------------------------------------------------------------
// ChronoVmConfig
// ---------------------------------------------------------------------------

#[test]
fn t130_config_new_trims_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://example.com/", "k");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
}

#[test]
fn t131_config_builder_with_template() {
    let cfg = ChronoVmConfig::new("https://example.com", "k").with_template("custom");
    assert_eq!(cfg.template, "custom");
}

#[test]
fn t132_config_builder_with_sizing() {
    let cfg = ChronoVmConfig::new("https://example.com", "k").with_vcpus(8).with_mem_mib(4096);
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
}

#[test]
fn t133_config_from_missing_api_key() {
    // Safe when env is unset; if set, this still returns Ok.
    let _ = ChronoVmConfig::from_env();
}

// ---------------------------------------------------------------------------
// ChronoVmClient / ChronoVmEngine construction
// ---------------------------------------------------------------------------

#[test]
fn t140_client_from_api_key() {
    let client = ChronoVmClient::from_api_key("demo").unwrap();
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
}

#[test]
fn t141_engine_from_api_key() {
    let engine = ChronoVmEngine::from_api_key("demo").unwrap();
    assert_eq!(engine.config().api_key, "demo");
}

#[test]
fn t142_bench_from_api_key() {
    let bench = ChronoVmHyperfineBench::from_api_key("demo").unwrap();
    assert_eq!(bench.bench_name(), "chronovm-hyperfine-bench");
}

#[test]
fn t143_client_collection_url() {
    let client = ChronoVmClient::from_api_key("demo").unwrap();
    assert_eq!(client.collection_url("/edge/v1/sandboxes"), "https://chronovm.com/edge/v1/sandboxes");
}

#[test]
fn t144_client_sandbox_subpath() {
    let client = ChronoVmClient::from_api_key("demo").unwrap();
    assert_eq!(
        client.sandbox_subpath("abc", "/checkpoint"),
        "https://chronovm.com/edge/v1/sandboxes/abc/checkpoint"
    );
}

// ---------------------------------------------------------------------------
// HyperfineWorkspaceSpec
// ---------------------------------------------------------------------------

#[test]
fn t150_workspace_spec_defaults() {
    let spec = HyperfineWorkspaceSpec::new("bench-1", "/workspace");
    assert_eq!(spec.workspace_id, "bench-1");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.validate().is_ok());
}

#[test]
fn t151_workspace_spec_paths() {
    let spec = HyperfineWorkspaceSpec::new("bench-1", "/workspace");
    assert_eq!(spec.bench_script_path(), "/workspace/run_bench.sh");
    assert_eq!(spec.export_dir(), "/workspace/.hyperfine/results");
    assert_eq!(spec.export_json_path(), "/workspace/.hyperfine/results/hyperfine-results.json");
}

#[test]
fn t152_workspace_spec_empty_id_invalid() {
    let spec = HyperfineWorkspaceSpec::new("", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t153_workspace_spec_relative_workdir_invalid() {
    let spec = HyperfineWorkspaceSpec::new("bench-1", "relative/path");
    assert!(spec.validate().is_err());
}

#[test]
fn t154_workspace_spec_zero_vcpus_invalid() {
    let spec = HyperfineWorkspaceSpec::new("bench-1", "/workspace").with_sizing(0, 2048);
    assert!(spec.validate().is_err());
}

#[test]
fn t155_workspace_spec_with_env() {
    let spec = HyperfineWorkspaceSpec::new("bench-1", "/workspace").with_env("CI", "true");
    assert_eq!(spec.env_vars.len(), 1);
    assert!(spec.validate().is_ok());
}

#[test]
fn t156_workspace_spec_empty_env_key_invalid() {
    let spec = HyperfineWorkspaceSpec::new("bench-1", "/workspace").with_env("", "true");
    assert!(spec.validate().is_err());
}

// ---------------------------------------------------------------------------
// HyperfineBenchSpec
// ---------------------------------------------------------------------------

#[test]
fn t160_bench_spec_defaults() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1");
    assert_eq!(spec.bench_id, "b0");
    assert_eq!(spec.runner_cmd, "hyperfine");
    assert_eq!(spec.commands, vec!["sleep 0.1".to_string()]);
    assert_eq!(spec.warmup_runs, 1);
    assert_eq!(spec.min_runs, 10);
    assert!(spec.prepare_cmd.is_none());
    assert!(spec.export_format.is_none());
    assert!(spec.export_path.is_none());
    assert!(!spec.shell_none);
    assert!(spec.cwd.is_none());
    assert!(spec.env.is_empty());
    assert!(spec.timeout_secs.is_none());
    assert!(spec.validate().is_ok());
}

#[test]
fn t161_bench_spec_empty_bench_id_invalid() {
    let spec = HyperfineBenchSpec::new("", "hyperfine", "sleep 0.1");
    assert!(spec.validate().is_err());
}

#[test]
fn t162_bench_spec_empty_runner_cmd_invalid() {
    let spec = HyperfineBenchSpec::new("b0", "", "sleep 0.1");
    assert!(spec.validate().is_err());
}

#[test]
fn t163_bench_spec_empty_commands_invalid() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1").with_commands(Vec::<String>::new());
    assert!(spec.validate().is_err());
}

#[test]
fn t164_bench_spec_zero_timeout_invalid() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1").with_timeout(0);
    assert!(spec.validate().is_err());
}

#[test]
fn t165_bench_spec_with_commands() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1")
        .with_commands(["sleep 0.1", "sleep 0.2"]);
    assert_eq!(spec.commands.len(), 2);
    assert!(spec.validate().is_ok());
}

#[test]
fn t166_bench_spec_with_export() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1")
        .with_export_format(HyperfineExportFormat::Markdown)
        .with_export_path("/workspace/out.md");
    assert_eq!(spec.export_format, Some(HyperfineExportFormat::Markdown));
    assert_eq!(spec.export_path, Some("/workspace/out.md".to_string()));
    assert!(spec.validate().is_ok());
}

#[test]
fn t167_bench_spec_with_shell_none() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1").with_shell_none();
    assert!(spec.shell_none);
    assert!(spec.validate().is_ok());
}

// ---------------------------------------------------------------------------
// build_hyperfine_command
// ---------------------------------------------------------------------------

#[test]
fn t170_build_hyperfine_command_basic() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1");
    let cmd = build_hyperfine_command(&spec).unwrap();
    assert!(cmd.starts_with("'hyperfine'"));
    assert!(cmd.contains("--warmup 1"));
    assert!(cmd.contains("--min-runs 10"));
    assert!(cmd.contains("'sleep 0.1'"));
}

#[test]
fn t171_build_hyperfine_command_export_json() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1")
        .with_export_format(HyperfineExportFormat::Json);
    let cmd = build_hyperfine_command(&spec).unwrap();
    assert!(cmd.contains("--export-json 'hyperfine-results.json'"));
}

#[test]
fn t172_build_hyperfine_command_export_markdown() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1")
        .with_export_format(HyperfineExportFormat::Markdown)
        .with_export_path("/workspace/out.md");
    let cmd = build_hyperfine_command(&spec).unwrap();
    assert!(cmd.contains("--export-markdown '/workspace/out.md'"));
    assert!(!cmd.contains("--export-json"));
}

#[test]
fn t173_build_hyperfine_command_export_csv() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1")
        .with_export_format(HyperfineExportFormat::Csv);
    let cmd = build_hyperfine_command(&spec).unwrap();
    assert!(cmd.contains("--export-csv 'hyperfine-results.csv'"));
}

#[test]
fn t174_build_hyperfine_command_prepare() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1")
        .with_prepare("cargo build --release");
    let cmd = build_hyperfine_command(&spec).unwrap();
    assert!(cmd.contains("--prepare 'cargo build --release'"));
}

#[test]
fn t175_build_hyperfine_command_warmup_minruns() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1")
        .with_warmup(5)
        .with_min_runs(50);
    let cmd = build_hyperfine_command(&spec).unwrap();
    assert!(cmd.contains("--warmup 5"));
    assert!(cmd.contains("--min-runs 50"));
}

#[test]
fn t176_build_hyperfine_command_empty_runner_invalid() {
    let spec = HyperfineBenchSpec::new("b0", "", "sleep 0.1");
    assert!(build_hyperfine_command(&spec).is_err());
}

#[test]
fn t177_build_hyperfine_command_empty_commands_invalid() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1").with_commands(Vec::<String>::new());
    assert!(build_hyperfine_command(&spec).is_err());
}

#[test]
fn t178_build_hyperfine_command_quoting() {
    let spec = HyperfineBenchSpec::new("b0", "/usr/local/bin/hyperfine", "echo 'hello world'");
    let cmd = build_hyperfine_command(&spec).unwrap();
    assert!(cmd.contains("/usr/local/bin/hyperfine"));
    assert!(cmd.contains("'echo '\\''hello world'\\'''"));
}

#[test]
fn t179_build_hyperfine_command_shell_none() {
    let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1").with_shell_none();
    let cmd = build_hyperfine_command(&spec).unwrap();
    assert!(cmd.contains("--shell=none"));
}

// ---------------------------------------------------------------------------
// HyperfineBenchOutcome
// ---------------------------------------------------------------------------

#[test]
fn t180_bench_outcome_is_success() {
    let o = HyperfineBenchOutcome {
        bench_id: "b".into(),
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 0,
    };
    assert!(o.is_success());
}

#[test]
fn t181_bench_outcome_is_failure() {
    let o = HyperfineBenchOutcome {
        bench_id: "b".into(),
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        exit_code: 1,
        stdout: String::new(),
        stderr: "err".into(),
        duration_ms: 10,
    };
    assert!(!o.is_success());
}

// ---------------------------------------------------------------------------
// HyperfineFanoutReport
// ---------------------------------------------------------------------------

#[test]
fn t190_fanout_report_retally() {
    let mk = |code: i32| HyperfineBenchOutcome {
        bench_id: "b".into(),
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 0,
    };
    let mut report = HyperfineFanoutReport {
        checkpoint_id: "ckpt".into(),
        outcomes: vec![mk(0), mk(1), mk(0)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 1);
    assert!(!report.all_passed());
}

#[test]
fn t191_fanout_report_all_passed() {
    let mk = || HyperfineBenchOutcome {
        bench_id: "b".into(),
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 0,
    };
    let report = HyperfineFanoutReport {
        checkpoint_id: "ckpt".into(),
        outcomes: vec![mk(), mk()],
        passed: 2,
        failed: 0,
    };
    assert!(report.all_passed());
}

#[test]
fn t192_fanout_report_empty_not_all_passed() {
    let report = HyperfineFanoutReport {
        checkpoint_id: "ckpt".into(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

// ---------------------------------------------------------------------------
// HyperfineWorkspace
// ---------------------------------------------------------------------------

#[test]
fn t200_workspace_is_ready() {
    let ws = HyperfineWorkspace {
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        template: DEFAULT_TEMPLATE.into(),
        workdir: "/workspace".into(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        bench_script_path: "/workspace/run_bench.sh".into(),
        frozen: false,
    };
    assert!(ws.is_ready());
}

#[test]
fn t201_workspace_frozen_not_ready() {
    let mut ws = HyperfineWorkspace {
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        template: DEFAULT_TEMPLATE.into(),
        workdir: "/workspace".into(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        bench_script_path: "/workspace/run_bench.sh".into(),
        frozen: false,
    };
    ws.frozen = true;
    assert!(!ws.is_ready());
}

#[test]
fn t202_workspace_env_pairs() {
    let ws = HyperfineWorkspace {
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        template: DEFAULT_TEMPLATE.into(),
        workdir: "/workspace".into(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("CI".into(), "true".into())],
        bench_script_path: "/workspace/run_bench.sh".into(),
        frozen: false,
    };
    let pairs = ws.env_pairs();
    assert_eq!(pairs, vec![("CI", "true")]);
}

// ---------------------------------------------------------------------------
// HyperfineWorkspaceSnapshot
// ---------------------------------------------------------------------------

#[test]
fn t210_snapshot_validate_ok() {
    let snap = HyperfineWorkspaceSnapshot::new("w", "ckpt", "hyperfine:w:cache");
    assert!(snap.validate().is_ok());
}

#[test]
fn t211_snapshot_validate_empty_workspace() {
    let snap = HyperfineWorkspaceSnapshot::new("", "ckpt", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t212_snapshot_validate_empty_checkpoint() {
    let snap = HyperfineWorkspaceSnapshot::new("w", "", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t213_snapshot_validate_empty_cache_key() {
    let snap = HyperfineWorkspaceSnapshot::new("w", "ckpt", "");
    assert!(snap.validate().is_err());
}

// ---------------------------------------------------------------------------
// derive_cache_key
// ---------------------------------------------------------------------------

#[test]
fn t220_derive_cache_key_deterministic() {
    let k1 = derive_cache_key(&[("run_bench.sh", b"x".as_slice())]);
    let k2 = derive_cache_key(&[("run_bench.sh", b"x".as_slice())]);
    let k3 = derive_cache_key(&[("run_bench.sh", b"y".as_slice())]);
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
    assert!(k1.starts_with("fnv1a:"));
}

#[test]
fn t221_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}

#[test]
fn t222_derive_cache_key_order_sensitive() {
    let k1 = derive_cache_key(&[("a.sh", b"x".as_slice()), ("b.sh", b"y".as_slice())]);
    let k2 = derive_cache_key(&[("b.sh", b"y".as_slice()), ("a.sh", b"x".as_slice())]);
    assert_ne!(k1, k2);
}

// ---------------------------------------------------------------------------
// Error / ErrorKind
// ---------------------------------------------------------------------------

#[test]
fn t230_error_kind_invalid() {
    let e = Error::Invalid("bad".into());
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn t231_error_kind_timeout() {
    let e = Error::Timeout("slow".into());
    assert_eq!(e.kind(), ErrorKind::Timeout);
}

#[test]
fn t232_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

#[test]
fn t233_error_from_reqwest() {
    let e: Error = Error::Http { operation: "x", message: "m".into() };
    assert_eq!(e.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// ExecResponse normalization
// ---------------------------------------------------------------------------

#[test]
fn t240_exec_response_into_outcome_no_sentinel() {
    let resp: ExecResponse = serde_json::from_str(r#"{"stdout":"hi","exit_code":0}"#).unwrap();
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 0);
    assert!(outcome.stdout.contains("hi"));
}

#[test]
fn t241_exec_response_into_outcome_with_sentinel() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"stdout":"hi\n__HYPERFINE_CVM_EXIT__:5","exit_code":0}"#).unwrap();
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 5);
    assert!(!outcome.stdout.contains(EXIT_SENTINEL_PREFIX));
}

// ---------------------------------------------------------------------------
// CreateSandboxResponse
// ---------------------------------------------------------------------------

#[test]
fn t250_create_sandbox_response_extract() {
    let resp: hyperfine_chronovm_bench::CreateSandboxResponse =
        serde_json::from_str(r#"{"vm_id":"abc"}"#).unwrap();
    assert_eq!(resp.extract_sandbox_id(), Some("abc".to_string()));
}

#[test]
fn t251_create_sandbox_request_serialize() {
    let req = CreateSandboxRequest {
        template: "coding-agent".into(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains("coding-agent"));
}

// ---------------------------------------------------------------------------
// clone_for_parallel isolation
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t260_clone_for_parallel_isolates_registry() {
    let engine = ChronoVmEngine::from_api_key("demo").unwrap();
    engine.register_sandbox("parent-bench", "sb-parent".into()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);

    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);

    // Parent registry unaffected by clone mutations.
    clone.register_sandbox("branch-bench", "sb-branch".into()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(clone.tracked_sandbox_count().await, 1);
}

#[tokio::test]
async fn t261_destroy_registered_unregisters_locally() {
    let engine = ChronoVmEngine::from_api_key("demo").unwrap();
    engine.register_sandbox("bench-1", "sb-1".into()).await;
    engine.register_sandbox("bench-2", "sb-2".into()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);

    // unregister_take_sandbox removes locally without any HTTP call.
    let taken = engine.unregister_take_sandbox("bench-1").await;
    assert_eq!(taken, Some("sb-1".to_string()));
    assert_eq!(engine.tracked_sandbox_count().await, 1);

    // Double-unregister is a no-op Ok (None).
    let taken2 = engine.unregister_take_sandbox("bench-1").await;
    assert_eq!(taken2, None);
    assert_eq!(engine.tracked_sandbox_count().await, 1);

    // Unregistering a never-registered name is None.
    let taken3 = engine.unregister_take_sandbox("never-existed").await;
    assert_eq!(taken3, None);
}

#[tokio::test]
async fn t262_resolve_sandbox_id_passthrough() {
    let engine = ChronoVmEngine::from_api_key("demo").unwrap();
    // Unregistered name resolves to itself.
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
    engine.register_sandbox("known", "sb-1".into()).await;
    assert_eq!(engine.resolve_sandbox_id("known").await, "sb-1");
}