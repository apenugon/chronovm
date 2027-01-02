//! Comprehensive unit tests for the candle ChronoVM inference/eval crate.

use candle_chronovm_runner::{
    build_candle_command, build_command_with_timeout, build_env_and_cwd_command,
    build_env_export, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, derive_cache_key, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    CandleDtype, CandleEnvReason, CandleEvalReport, CandleJobOutcome, CandleJobSpec,
    CandleKvmRunner, CandleWorkspace, CandleWorkspaceSnapshot, CandleWorkspaceSpec,
    ChronoVmCandleRunner, ChronoVmClient, ChronoVmConfig, ChronoVmEngine, CreateSandboxRequest,
    Error, ErrorKind, ExecOutcome, API_KEY_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL,
    DEFAULT_CANDLE_WORKDIR, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, MODEL_MANIFEST_RELATIVE, UNKNOWN_EXIT_CODE,
};

const BIN: &str = "/usr/local/bin/candle-infer";
const MODEL: &str = "hf-internal-testing/tiny-random-gpt2";

fn job(job_id: &str) -> CandleJobSpec {
    CandleJobSpec::new(job_id, BIN, MODEL, "The capital of France is")
}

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
    assert_eq!(DEFAULT_CANDLE_WORKDIR, "/workspace");
}

#[test]
fn t04_sentinel_constants() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__CANDLE_CVM_EXIT__:");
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
    assert_eq!(candle_chronovm_runner::BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(candle_chronovm_runner::WORKDIR_ENV, "CHRONOVM_WORKDIR");
    assert_eq!(MODEL_MANIFEST_RELATIVE, "models.json");
}

// ---------------------------------------------------------------------------
// shell quoting
// ---------------------------------------------------------------------------

#[test]
fn t07_shell_quote_plain() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn t08_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn t09_shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn t10_shell_quote_spaces_and_dollars() {
    assert_eq!(shell_quote("a b $HOME"), "'a b $HOME'");
}

#[test]
fn t11_shell_quote_newline_preserved_inside_quotes() {
    let q = shell_quote("line1\nline2");
    assert!(q.starts_with('\''));
    assert!(q.ends_with('\''));
    assert!(q.contains('\n'));
}

#[test]
fn t12_shell_quote_backslash_literal() {
    assert_eq!(shell_quote("a\\b"), "'a\\b'");
}

// ---------------------------------------------------------------------------
// export env wrapping
// ---------------------------------------------------------------------------

#[test]
fn t13_build_env_export_simple() {
    assert_eq!(build_env_export("FOO", "bar"), "export 'FOO'='bar'");
}

#[test]
fn t14_build_env_export_quoting() {
    assert_eq!(
        build_env_export("MSG", "it's $1"),
        r"export 'MSG'='it'\''s $1'"
    );
}

#[test]
fn t15_build_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("candle-infer run", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && candle-infer run");
}

#[test]
fn t16_build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("candle-infer run", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && candle-infer run");
}

#[test]
fn t17_build_env_and_cwd_command_both() {
    let cmd = build_env_and_cwd_command(
        "candle-infer run",
        Some("/src"),
        &[("A", "1"), ("B", "2")],
    );
    assert_eq!(
        cmd,
        "cd '/src' && export 'A'='1' && export 'B'='2' && candle-infer run"
    );
}

#[test]
fn t18_build_env_and_cwd_command_no_cwd() {
    let cmd = build_env_and_cwd_command("echo hi", None, &[]);
    assert_eq!(cmd, "echo hi");
}

#[test]
fn t19_build_env_and_cwd_command_blank_cwd_ignored() {
    let cmd = build_env_and_cwd_command("echo hi", Some("   "), &[]);
    assert_eq!(cmd, "echo hi");
}

// ---------------------------------------------------------------------------
// candle CLI rendering
// ---------------------------------------------------------------------------

#[test]
fn t20_build_candle_command_minimal() {
    let cmd = build_candle_command(&job("j0")).expect("cmd");
    assert_eq!(
        cmd,
        format!("'/usr/local/bin/candle-infer' --model '{}' --prompt '{}' --dtype 'F32' --max-tokens 32", MODEL, "The capital of France is")
    );
}

#[test]
fn t21_build_candle_command_all_dtypes() {
    for dtype in [CandleDtype::F32, CandleDtype::F16, CandleDtype::Bf16, CandleDtype::Q4K, CandleDtype::Q8_0] {
        let cmd = build_candle_command(&job("j0").with_dtype(dtype)).expect("cmd");
        assert!(
            cmd.contains(&format!("--dtype '{}'", dtype.as_str())),
            "cmd: {cmd}"
        );
    }
}

#[test]
fn t22_build_candle_command_temperature_and_seed() {
    let cmd = build_candle_command(&job("j0").with_temperature(0.7).with_seed(42)).expect("cmd");
    assert!(cmd.contains("--temperature 0.7"), "cmd: {cmd}");
    assert!(cmd.contains("--seed 42"), "cmd: {cmd}");
}

#[test]
fn t23_build_candle_command_nan_temperature_dropped() {
    let cmd = build_candle_command(&job("j0").with_temperature(f32::NAN)).expect("cmd");
    assert!(!cmd.contains("--temperature"), "cmd: {cmd}");
    let cmd2 = build_candle_command(&job("j0").with_temperature(f32::INFINITY)).expect("cmd");
    assert!(!cmd2.contains("--temperature"), "cmd: {cmd2}");
}

#[test]
fn t24_build_candle_command_prompt_quoted_literally() {
    let spec = CandleJobSpec::new("j0", BIN, MODEL, "say $HOME & 'hi'; rm -rf /");
    let cmd = build_candle_command(&spec).expect("cmd");
    assert!(cmd.contains("--prompt 'say $HOME & '\\''hi'\\''; rm -rf /'"), "cmd: {cmd}");
}

#[test]
fn t25_build_candle_command_extra_args_quoted() {
    let spec = job("j0").with_extra_args(["--top-k", "a b", "  "]);
    let cmd = build_candle_command(&spec).expect("cmd");
    assert!(cmd.ends_with("'--top-k' 'a b'"), "cmd: {cmd}");
    // Blank extra args are dropped.
    assert!(!cmd.ends_with("''"), "cmd: {cmd}");
}

#[test]
fn t26_build_candle_command_missing_fields_error() {
    let err = build_candle_command(&CandleJobSpec::new("j0", "", MODEL, "x"))
        .expect_err("empty binary");
    assert_eq!(err.kind(), ErrorKind::Invalid);

    let err2 = build_candle_command(&CandleJobSpec::new("j0", BIN, "  ", "x"))
        .expect_err("empty model");
    assert_eq!(err2.kind(), ErrorKind::Invalid);

    let err3 = build_candle_command(&CandleJobSpec::new("j0", BIN, MODEL, "\t"))
        .expect_err("blank prompt");
    assert_eq!(err3.kind(), ErrorKind::Invalid);
}

#[test]
fn t27_build_candle_command_zero_max_tokens_errors() {
    let err = build_candle_command(&job("j0").with_max_tokens(0)).expect_err("err");
    assert!(err.to_string().contains("max_tokens"));
}

#[test]
fn t28_job_spec_rendered_command_matches_helper() {
    let spec = job("j0").with_dtype(CandleDtype::Q8_0).with_seed(1);
    assert_eq!(spec.rendered_command().expect("cmd"), build_candle_command(&spec).expect("cmd"));
}

#[test]
fn t29_job_spec_rendered_command_errors_propagate() {
    let spec = CandleJobSpec::new("  ", BIN, MODEL, "x");
    assert!(spec.rendered_command().is_err());
}

#[test]
fn t30_build_candle_command_out_of_range_temperature_errors() {
    let err = build_candle_command(&job("j0").with_temperature(3.0)).expect_err("err");
    assert!(err.to_string().contains("temperature"));
    assert!(build_candle_command(&job("j0").with_temperature(2.0)).is_ok());
    assert!(build_candle_command(&job("j0").with_temperature(0.0)).is_ok());
}

// ---------------------------------------------------------------------------
// dtype helpers
// ---------------------------------------------------------------------------

#[test]
fn t31_dtype_as_str_and_serde() {
    assert_eq!(CandleDtype::F32.as_str(), "F32");
    assert_eq!(CandleDtype::F16.as_str(), "F16");
    assert_eq!(CandleDtype::Bf16.as_str(), "Bf16");
    assert_eq!(CandleDtype::Q4K.as_str(), "Q4K");
    assert_eq!(CandleDtype::Q8_0.as_str(), "Q8_0");
    let json = serde_json::to_string(&CandleDtype::Q8_0).expect("ser");
    assert_eq!(json, "\"Q8_0\"");
    let back: CandleDtype = serde_json::from_str(&json).expect("de");
    assert_eq!(back, CandleDtype::Q8_0);
}

#[test]
fn t32_dtype_bytes_per_element() {
    assert_eq!(CandleDtype::F32.bytes_per_element(), 4);
    assert_eq!(CandleDtype::F16.bytes_per_element(), 2);
    assert_eq!(CandleDtype::Bf16.bytes_per_element(), 2);
    assert_eq!(CandleDtype::Q4K.bytes_per_element(), 1);
    assert_eq!(CandleDtype::Q8_0.bytes_per_element(), 1);
}

#[test]
fn t33_dtype_estimated_weight_mib() {
    // 1_048_576 params at F32 == 4 MiB.
    assert_eq!(CandleDtype::F32.estimated_weight_mib(1_048_576), 4);
    assert_eq!(CandleDtype::F16.estimated_weight_mib(1_048_576), 2);
    assert_eq!(CandleDtype::Q4K.estimated_weight_mib(1_048_576), 1);
    // Saturating, no panic on huge param counts.
    assert!(CandleDtype::F32.estimated_weight_mib(u64::MAX / 2) > 0);
}

#[test]
fn t34_dtype_is_quantized() {
    assert!(!CandleDtype::F32.is_quantized());
    assert!(!CandleDtype::F16.is_quantized());
    assert!(!CandleDtype::Bf16.is_quantized());
    assert!(CandleDtype::Q4K.is_quantized());
    assert!(CandleDtype::Q8_0.is_quantized());
}

// ---------------------------------------------------------------------------
// workspace path helpers & validation
// ---------------------------------------------------------------------------

#[test]
fn t35_workspace_paths() {
    let spec = CandleWorkspaceSpec::new("e", "/workspace");
    assert_eq!(spec.model_cache_dir(), "/workspace/models");
    assert_eq!(spec.manifest_path(), "/workspace/models.json");
}

#[test]
fn t36_workspace_paths_trailing_slash() {
    let spec = CandleWorkspaceSpec::new("e", "/workspace/");
    assert_eq!(spec.model_cache_dir(), "/workspace/models");
    assert_eq!(spec.manifest_path(), "/workspace/models.json");
}

#[test]
fn t37_workspace_spec_valid() {
    let spec = CandleWorkspaceSpec::new("e", "/workspace").with_env("CI", "true");
    assert!(spec.validate().is_ok());
}

#[test]
fn t38_workspace_spec_empty_workspace_id() {
    assert!(CandleWorkspaceSpec::new("", "/workspace").validate().is_err());
    assert!(CandleWorkspaceSpec::new("   ", "/w").validate().is_err());
}

#[test]
fn t39_workspace_spec_relative_workdir() {
    let spec = CandleWorkspaceSpec::new("e", "relative/path");
    let err = spec.validate().expect_err("err");
    assert!(err.to_string().contains("absolute"));
}

#[test]
fn t40_workspace_spec_empty_template() {
    assert!(CandleWorkspaceSpec::new("e", "/w").with_template("").validate().is_err());
}

#[test]
fn t41_workspace_spec_zero_vcpus() {
    assert!(CandleWorkspaceSpec::new("e", "/w").with_sizing(0, 1024).validate().is_err());
}

#[test]
fn t42_workspace_spec_zero_mem() {
    assert!(CandleWorkspaceSpec::new("e", "/w").with_sizing(2, 0).validate().is_err());
}

#[test]
fn t43_workspace_spec_empty_env_key() {
    assert!(CandleWorkspaceSpec::new("e", "/w").with_env("", "v").validate().is_err());
}

// ---------------------------------------------------------------------------
// job spec validation
// ---------------------------------------------------------------------------

#[test]
fn t44_job_spec_valid() {
    let spec = job("j0")
        .with_env("A", "1")
        .with_timeout(60)
        .with_dtype(CandleDtype::F16);
    assert!(spec.validate().is_ok());
}

#[test]
fn t45_job_spec_empty_job_id() {
    let spec = CandleJobSpec::new("   ", BIN, MODEL, "x");
    assert!(spec.validate().is_err());
}

#[test]
fn t46_job_spec_empty_binary_path() {
    let spec = CandleJobSpec::new("j0", "  ", MODEL, "x");
    let err = spec.validate().expect_err("err");
    assert!(err.to_string().contains("binary_path"));
}

#[test]
fn t47_job_spec_empty_prompt() {
    let spec = CandleJobSpec::new("j0", BIN, MODEL, " ");
    let err = spec.validate().expect_err("err");
    assert!(err.to_string().contains("prompt"));
}

#[test]
fn t48_job_spec_empty_env_key() {
    let spec = job("j0").with_env("", "v");
    assert!(spec.validate().is_err());
}

#[test]
fn t49_job_spec_zero_timeout() {
    assert!(job("j0").with_timeout(0).validate().is_err());
    assert!(job("j0").with_timeout(1).validate().is_ok());
}

#[test]
fn t50_job_spec_bad_temperature() {
    assert!(job("j0").with_temperature(-0.1).validate().is_err());
    assert!(job("j0").with_temperature(2.5).validate().is_err());
    assert!(job("j0").with_temperature(1.0).validate().is_ok());
}

#[test]
fn t51_job_spec_builder_chain() {
    let spec = job("j0")
        .with_dtype(CandleDtype::Q4K)
        .with_max_tokens(128)
        .with_temperature(0.3)
        .with_seed(9)
        .with_extra_arg("--greedy")
        .with_extra_args(["--beam", "4"])
        .with_cwd("/workspace/evals")
        .with_env("CANDLE_THREADS", "8")
        .with_timeout(120);
    assert_eq!(spec.dtype, CandleDtype::Q4K);
    assert_eq!(spec.max_tokens, 128);
    assert_eq!(spec.temperature, Some(0.3));
    assert_eq!(spec.seed, Some(9));
    assert_eq!(spec.extra_args, vec!["--greedy", "--beam", "4"]);
    assert_eq!(spec.cwd.as_deref(), Some("/workspace/evals"));
    assert_eq!(spec.env.len(), 1);
    assert_eq!(spec.timeout_secs, Some(120));
    assert!(spec.validate().is_ok());
}

// ---------------------------------------------------------------------------
// timeout wrapping
// ---------------------------------------------------------------------------

#[test]
fn t52_build_command_with_timeout() {
    let cmd = build_command_with_timeout("candle-infer run", Some("/w"), Some(30));
    assert_eq!(cmd, r"timeout 30 sh -c 'cd '\''/w'\'' && candle-infer run'");
}

#[test]
fn t53_build_command_no_timeout() {
    let cmd = build_command_with_timeout("candle-infer run", None, None);
    assert_eq!(cmd, "candle-infer run");
}

#[test]
fn t54_build_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("echo", None, Some(0));
    assert_eq!(cmd, "echo");
}

#[test]
fn t55_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// sentinel wrapping & extraction
// ---------------------------------------------------------------------------

#[test]
fn t56_build_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("__rc=$?"));
    assert!(wrapped.starts_with("(echo hi)"));
}

#[test]
fn t57_extract_exit_code_candle_sentinel() {
    let raw = "output line\n__CANDLE_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains("__CANDLE_CVM_EXIT__"));
}

#[test]
fn t58_extract_exit_code_nonzero() {
    let (clean, code) = extract_exit_code("boom\n__CANDLE_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean, "boom\n");
}

#[test]
fn t59_extract_exit_code_cmd_done_fallback() {
    let (clean, code) = extract_exit_code("out\n__CMD_DONE__:7\n");
    assert_eq!(code, 7);
    assert_eq!(clean, "out\n");
}

#[test]
fn t60_extract_exit_code_candle_wins_over_cmd_done() {
    let raw = "out\n__CMD_DONE__:7\n__CANDLE_CVM_EXIT__:3\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 3);
    assert_eq!(clean, "out\n");
}

#[test]
fn t61_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("candle output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "candle output\n");
}

#[test]
fn t62_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

#[test]
fn t63_extract_exit_code_malformed_sentinel_ignored() {
    let (clean, code) = extract_exit_code("x\n__CANDLE_CVM_EXIT__:not-a-number\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "x\n");
}

// ---------------------------------------------------------------------------
// base64 I/O
// ---------------------------------------------------------------------------

#[test]
fn t64_base64_roundtrip() {
    let data = b"hello candle weights\x00\xff";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, data);
}

#[test]
fn t65_decode_base64_lenient_strips_whitespace() {
    let dec = decode_base64_lenient(" aGVs bG8=\n").expect("decode");
    assert_eq!(dec, b"hello");
}

#[test]
fn t66_decode_base64_empty_is_empty_vec() {
    let dec = decode_base64_lenient("  \n ").expect("empty");
    assert!(dec.is_empty());
}

#[test]
fn t67_decode_base64_invalid_returns_none() {
    assert!(decode_base64_lenient("!!!!not-base64!!!!").is_none());
}

#[test]
fn t68_write_and_read_file_scripts() {
    let w = build_write_file_script("/w/models.json", "aGVsbG8=");
    assert!(w.contains("base64 -d"));
    assert!(w.contains("/w/models.json"));
    assert!(w.contains("mkdir -p"));
    let r = build_read_file_script("/w/models.json");
    assert_eq!(r, "base64 '/w/models.json'");
}

#[test]
fn t69_mkdir_script_quoted() {
    assert_eq!(build_mkdir_script("/my dir"), "mkdir -p '/my dir'");
}

// ---------------------------------------------------------------------------
// error mapping & classification
// ---------------------------------------------------------------------------

#[test]
fn t70_map_status_error_auth() {
    let e = map_status_error(reqwest::StatusCode::UNAUTHORIZED, "nope", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
    let e2 = map_status_error(reqwest::StatusCode::FORBIDDEN, "nope", "exec");
    assert_eq!(e2.kind(), ErrorKind::Denied);
}

#[test]
fn t71_map_status_error_not_found() {
    let e = map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t72_map_status_error_conflict() {
    let e = map_status_error(reqwest::StatusCode::CONFLICT, "dupe", "create sandbox");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn t73_map_status_error_rate_limit() {
    let e = map_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "slow", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
    let e2 = map_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "down", "exec");
    assert_eq!(e2.kind(), ErrorKind::Unavailable);
}

#[test]
fn t74_map_status_error_other_is_http() {
    let e = map_status_error(reqwest::StatusCode::BAD_GATEWAY, "bad", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("502"));
}

#[test]
fn t75_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn t76_error_variants_classify() {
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
    assert_eq!(
        Error::Decode { operation: "exec", message: "x".into() }.kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Http { operation: "exec", message: "x".into() }.kind(),
        ErrorKind::Failed
    );
}

#[test]
fn t77_missing_api_key_message_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("chronovm.com"));
}

#[test]
fn t78_from_serde_json_error() {
    let e: Error = serde_json::from_str::<u32>("not-an-int").expect_err("err").into();
    assert_eq!(e.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// config builders
// ---------------------------------------------------------------------------

#[test]
fn t79_config_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com///", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
}

#[test]
fn t80_config_builder_overrides() {
    let cfg = ChronoVmConfig::new("https://x", "k")
        .with_template("t")
        .with_vcpus(8)
        .with_mem_mib(4096)
        .with_workdir("/data");
    assert_eq!(cfg.template, "t");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/data");
}

#[test]
fn t81_config_from_env_missing_key() {
    std::env::remove_var(API_KEY_ENV);
    let err = ChronoVmConfig::from_env().expect_err("missing key");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t82_config_from_lookup_filters_blank() {
    std::env::remove_var("CANDLE_CVM_UNIT_BLANK");
    assert!(ChronoVmConfig::from_lookup("CANDLE_CVM_UNIT_BLANK").is_none());
    std::env::set_var("CANDLE_CVM_UNIT_BLANK", "   ");
    assert!(ChronoVmConfig::from_lookup("CANDLE_CVM_UNIT_BLANK").is_none());
    std::env::set_var("CANDLE_CVM_UNIT_BLANK", " value ");
    assert_eq!(
        ChronoVmConfig::from_lookup("CANDLE_CVM_UNIT_BLANK").as_deref(),
        Some("value")
    );
    std::env::remove_var("CANDLE_CVM_UNIT_BLANK");
}

// ---------------------------------------------------------------------------
// client & engine builders (offline)
// ---------------------------------------------------------------------------

#[test]
fn t83_client_builds_offline() {
    let client = ChronoVmClient::from_api_key("cvm_trk_test").expect("client");
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().api_key, "cvm_trk_test");
}

#[test]
fn t84_client_url_helpers() {
    let client = ChronoVmClient::from_api_key("k").expect("client");
    assert_eq!(
        client.collection_url("/edge/v1/sandboxes"),
        "https://chronovm.com/edge/v1/sandboxes"
    );
    assert_eq!(
        client.collection_url("edge/v1/sandboxes/"),
        "https://chronovm.com/edge/v1/sandboxes/"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "/exec"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/exec"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "exec"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/exec"
    );
}

#[test]
fn t85_engine_builds_offline_with_defaults() {
    let engine = ChronoVmEngine::from_api_key("cvm_trk_test").expect("engine");
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
    assert_eq!(engine.config().vcpus, DEFAULT_VCPUS);
    assert_eq!(engine.config().workdir, DEFAULT_WORKDIR);
}

#[tokio::test]
async fn t86_engine_clone_for_parallel_has_fresh_registry() {
    let engine = ChronoVmEngine::from_api_key("k").expect("engine");
    engine.register_sandbox("parent", "sb-parent".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    let clone = engine.clone_for_parallel();
    // The clone shares config but not registry contents.
    assert_eq!(clone.config().api_key, engine.config().api_key);
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    assert_eq!(engine.tracked_sandbox_count().await, 1);
}

#[tokio::test]
async fn t87_engine_register_resolve_unregister() {
    let engine = ChronoVmEngine::from_api_key("k").expect("engine");
    assert_eq!(engine.resolve_sandbox_id("logical").await, "logical");
    engine.register_sandbox("logical", "sb-42".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("logical").await, "sb-42");
    assert_eq!(engine.tracked_sandbox_names().await, vec!["logical".to_string()]);
    let taken = engine.unregister_take_sandbox("logical").await;
    assert_eq!(taken.as_deref(), Some("sb-42"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    assert!(engine.unregister_take_sandbox("logical").await.is_none());
}

#[test]
fn t88_exec_response_outcome_no_sentinel() {
    let resp: candle_chronovm_runner::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hello", "stderr": "", "exit_code": 0}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "hello\n");
    assert!(out.is_success());
}

#[test]
fn t89_exec_response_outcome_with_sentinel() {
    let resp: candle_chronovm_runner::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hi\n__CANDLE_CVM_EXIT__:5\n"}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 5);
    assert_eq!(out.stdout, "hi\n");
    assert!(!out.is_success());
}

#[test]
fn t90_exec_response_daemon_priority() {
    let resp: candle_chronovm_runner::ExecResponse = serde_json::from_str(
        r#"{"stdout": "top", "daemon": {"clean_stdout": "clean", "exit_code": 3}}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "clean\n");
    assert_eq!(out.exit_code, 3);
}

#[test]
fn t91_exec_response_daemon_stdout_fallback() {
    let resp: candle_chronovm_runner::ExecResponse = serde_json::from_str(
        r#"{"stdout": "top", "daemon": {"stdout": "daemon-out", "stderr": "e"}}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "daemon-out\n");
    assert_eq!(out.stderr, "e");
}

#[test]
fn t92_create_request_serialization() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let json = serde_json::to_value(&req).expect("serialize");
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 4);
    assert_eq!(json["mem_mib"], 4096);
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t93_extract_checkpoint_id_daemon() {
    let v: serde_json::Value = serde_json::from_str(r#"{"daemon": {"ckpt_id": "c-1"}}"#)
        .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-1"));
}

#[test]
fn t94_extract_checkpoint_id_top_level() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id": "c-2"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-2"));
}

#[test]
fn t95_extract_checkpoint_id_missing() {
    let v: serde_json::Value = serde_json::from_str(r#"{"other": true}"#).expect("json");
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t96_extract_checkpoint_id_prefers_daemon() {
    let v: serde_json::Value = serde_json::from_str(
        r#"{"daemon": {"ckpt_id": "d-1"}, "id": "t-1"}"#,
    )
    .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("d-1"));
}

// ---------------------------------------------------------------------------
// serde roundtrips
// ---------------------------------------------------------------------------

#[test]
fn t97_workspace_spec_serde_roundtrip() {
    let spec = CandleWorkspaceSpec::new("e", "/workspace")
        .with_env("HF_HUB_OFFLINE", "1")
        .with_sizing(4, 4096);
    let json = serde_json::to_string(&spec).expect("ser");
    let back: CandleWorkspaceSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, spec);
}

#[test]
fn t98_job_spec_serde_roundtrip() {
    let spec = job("j0")
        .with_dtype(CandleDtype::Q4K)
        .with_temperature(0.5)
        .with_seed(3)
        .with_timeout(10);
    let json = serde_json::to_string(&spec).expect("ser");
    let back: CandleJobSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, spec);
}

#[test]
fn t99_job_outcome_serde_roundtrip() {
    let outcome = CandleJobOutcome {
        job_id: "j0".to_string(),
        model_id: MODEL.to_string(),
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 12,
    };
    let json = serde_json::to_string(&outcome).expect("ser");
    let back: CandleJobOutcome = serde_json::from_str(&json).expect("de");
    assert_eq!(back, outcome);
}

#[test]
fn t100_snapshot_serde_roundtrip() {
    let snap = CandleWorkspaceSnapshot::new("e", "ckpt-1", "candle:e:k");
    let json = serde_json::to_string(&snap).expect("ser");
    let back: CandleWorkspaceSnapshot = serde_json::from_str(&json).expect("de");
    assert_eq!(back, snap);
}

#[test]
fn t101_env_reason_serde_snake_case() {
    let r = CandleEnvReason::ParallelCoWFanout;
    let json = serde_json::to_string(&r).expect("ser");
    assert_eq!(json, "\"parallel_co_w_fanout\"");
    assert_eq!(r.as_str(), "parallel_cow_fanout");
    let back: CandleEnvReason = serde_json::from_str(&json).expect("de");
    assert_eq!(back, r);
}

#[test]
fn t102_workspace_handle_serde_roundtrip() {
    let ws = CandleWorkspace {
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        model_cache_dir: "/workspace/models".to_string(),
        manifest_path: "/workspace/models.json".to_string(),
        frozen: false,
    };
    let json = serde_json::to_string(&ws).expect("ser");
    let back: CandleWorkspace = serde_json::from_str(&json).expect("de");
    assert_eq!(back, ws);
    assert!(back.is_ready());
}

// ---------------------------------------------------------------------------
// report tallies & domain helpers
// ---------------------------------------------------------------------------

fn outcome(job_id: &str, code: i32, ms: u64) -> CandleJobOutcome {
    CandleJobOutcome {
        job_id: job_id.to_string(),
        model_id: MODEL.to_string(),
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: ms,
    }
}

#[test]
fn t103_report_retally_all_pass() {
    let mut report = CandleEvalReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![outcome("a", 0, 5), outcome("b", 0, 7)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert!(report.all_passed());
    assert_eq!(report.mean_success_duration_ms(), 6);
}

#[test]
fn t104_report_retally_mixed() {
    let mut report = CandleEvalReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![outcome("a", 0, 10), outcome("b", 1, 20), outcome("c", 127, 30)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 2);
    assert!(!report.all_passed());
    assert_eq!(report.mean_success_duration_ms(), 10);
}

#[test]
fn t105_report_empty_not_all_passed() {
    let report = CandleEvalReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
    assert_eq!(report.mean_success_duration_ms(), 0);
}

#[test]
fn t106_outcome_is_success_and_trimmed_stdout() {
    assert!(outcome("a", 0, 1).is_success());
    assert!(!outcome("a", 1, 1).is_success());
    let mut o = outcome("a", 0, 1);
    o.stdout = "  hello world\n\n".to_string();
    assert_eq!(o.trimmed_stdout(), "hello world");
}

#[test]
fn t107_snapshot_validation() {
    assert!(CandleWorkspaceSnapshot::new("e", "c", "k").validate().is_ok());
    assert!(CandleWorkspaceSnapshot::new("", "c", "k").validate().is_err());
    assert!(CandleWorkspaceSnapshot::new("e", "", "k").validate().is_err());
    assert!(CandleWorkspaceSnapshot::new("e", "c", "").validate().is_err());
}

#[test]
fn t108_workspace_helpers() {
    let ws = CandleWorkspace {
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("A".to_string(), "1".to_string())],
        model_cache_dir: "/workspace/models".to_string(),
        manifest_path: "/workspace/models.json".to_string(),
        frozen: true,
    };
    assert!(!ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("A", "1")]);
}

#[test]
fn t109_derive_cache_key_deterministic_and_sensitive() {
    let k1 = derive_cache_key(&[("models.json", b"x".as_slice()), ("tokenizer.json", b"y".as_slice())]);
    let k2 = derive_cache_key(&[("models.json", b"x".as_slice()), ("tokenizer.json", b"y".as_slice())]);
    let k3 = derive_cache_key(&[("models.json", b"x".as_slice()), ("tokenizer.json", b"z".as_slice())]);
    assert!(k1.starts_with("fnv1a:"));
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
}

#[test]
fn t110_derive_cache_key_order_sensitive_and_empty() {
    let k1 = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let k2 = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(k1, k2);
    assert!(derive_cache_key(&[]).starts_with("fnv1a:"));
}

// ---------------------------------------------------------------------------
// offline runner behavior
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t111_runner_builds_offline() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    assert_eq!(runner.runner_name(), "chronovm-candle-runner");
    assert_eq!(runner.tracked_workspace_count().await, 0);
    assert_eq!(runner.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t112_runner_arc_helper_shares_state() {
    let engine = ChronoVmEngine::from_api_key("k").expect("engine");
    let runner = ChronoVmCandleRunner::arc(engine);
    assert_eq!(runner.runner_name(), "chronovm-candle-runner");
    // The Arc'd runner is cheaply cloneable and shares the same state, so
    // tracking a snapshot through one clone is visible to the other.
    let clone = runner.clone();
    let snap = CandleWorkspaceSnapshot::new("e", "c", "candle:shared:tag");
    clone.track_snapshot(&snap).await;
    assert_eq!(runner.tracked_snapshot_count().await, 1);
    assert_eq!(clone.tracked_snapshot_count().await, 1);
    assert!(runner.get_snapshot("candle:shared:tag").await.is_some());
    assert!(clone.get_snapshot("candle:shared:tag").await.is_some());
}

#[tokio::test]
async fn t113_runner_unknown_workspace_state_error() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner
        .run_job("nope", &job("j0"))
        .await
        .expect_err("unknown env");
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown workspace"));
}

#[tokio::test]
async fn t114_runner_run_job_empty_workspace_id() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner.run_job("", &job("j0")).await.expect_err("empty env");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t115_runner_run_job_invalid_job_spec() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let bad = CandleJobSpec::new("j0", BIN, MODEL, "");
    // Validation runs before workspace lookup, so the error is Invalid.
    let err = runner.run_job("nope", &bad).await.expect_err("bad job");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t116_runner_read_file_empty_paths() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    assert!(runner.read_workspace_file("", "/w/a").await.is_err());
    assert!(runner.read_workspace_file("e", " ").await.is_err());
}

#[tokio::test]
async fn t117_runner_snapshot_empty_cache_key() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner.snapshot_model_workspace("e", " ").await.expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    let err2 = runner.snapshot_model_workspace(" ", "k").await.expect_err("err");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t118_runner_fanout_empty_jobs() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let snap = CandleWorkspaceSnapshot::new("e", "c", "k");
    let err = runner.fanout_eval_cow("e", &snap, &[]).await.expect_err("empty");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t119_runner_fanout_too_wide() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let snap = CandleWorkspaceSnapshot::new("e", "c", "k");
    let jobs: Vec<CandleJobSpec> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| job(&format!("s{i}")))
        .collect();
    let err = runner
        .fanout_eval_cow("e", &snap, &jobs)
        .await
        .expect_err("too wide");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("32"));
}

#[tokio::test]
async fn t120_runner_fanout_snapshot_workspace_mismatch() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let snap = CandleWorkspaceSnapshot::new("other-env", "c", "k");
    let err = runner
        .fanout_eval_cow("e", &snap, &[job("s0")])
        .await
        .expect_err("mismatch");
    assert!(err.to_string().contains("unknown workspace")
        || err.to_string().contains("belongs to workspace"));
}

#[tokio::test]
async fn t121_runner_fanout_invalid_snapshot() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let snap = CandleWorkspaceSnapshot::new(" ", "c", "k");
    let err = runner
        .fanout_eval_cow("e", &snap, &[job("s0")])
        .await
        .expect_err("bad snapshot");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t122_runner_destroy_unknown_workspace_is_idempotent() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    runner.destroy_workspace("never-existed").await.expect("idempotent");
}

#[tokio::test]
async fn t123_runner_destroy_all_offline_clean() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    runner.destroy_all().await.expect("clean");
    assert_eq!(runner.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t124_runner_sync_manifest_empty_inputs() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner.sync_manifest("", "{}").await.expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    let err2 = runner.sync_manifest("e", "   ").await.expect_err("err");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t125_runner_provision_empty_spec_fails_before_network() {
    let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner
        .provision_workspace(&CandleWorkspaceSpec::new("", "/workspace"))
        .await
        .expect_err("empty id");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t126_runner_snapshot_and_workspace_trackers_isolated() {
    let runner = ChronoVmCandleRunner::from_api_key("k").expect("runner");
    let snap = CandleWorkspaceSnapshot::new("e", "c", "candle:e:tag");
    runner.track_snapshot(&snap).await;
    assert_eq!(runner.tracked_snapshot_count().await, 1);
    let got = runner.get_snapshot("candle:e:tag").await;
    assert_eq!(got, Some(snap.clone()));
    assert!(runner.get_snapshot("other").await.is_none());
    runner.destroy_all().await.expect("clean");
    assert_eq!(runner.tracked_snapshot_count().await, 0);
    assert!(runner.get_snapshot("candle:e:tag").await.is_none());
}

#[tokio::test]
async fn t127_runner_get_workspace_unknown_is_none() {
    let runner = ChronoVmCandleRunner::from_api_key("k").expect("runner");
    assert!(runner.get_workspace("nope").await.is_none());
    assert!(runner
        .engine()
        .resolve_sandbox_id("nope")
        .await
        .eq("nope"));
}

// ---------------------------------------------------------------------------
// exec outcome helper
// ---------------------------------------------------------------------------

#[test]
fn t128_exec_outcome_struct() {
    let out = ExecOutcome {
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(out.is_success());
    assert!(!ExecOutcome { stdout: String::new(), stderr: String::new(), exit_code: 2 }.is_success());
}

#[test]
fn t129_candle_default_workdir_matches_client_default() {
    assert_eq!(DEFAULT_CANDLE_WORKDIR, DEFAULT_WORKDIR);
}

#[test]
fn t130_workspace_spec_default_template_is_coding_agent() {
    let spec = CandleWorkspaceSpec::new("e", "/workspace");
    assert_eq!(spec.template, "coding-agent");
    assert_eq!(
        CandleWorkspaceSpec::new("e", "/workspace").with_template("custom").template,
        "custom"
    );
}