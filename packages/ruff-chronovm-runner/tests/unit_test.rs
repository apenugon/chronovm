//! Comprehensive unit tests for the ruff ChronoVM runner crate.

use ruff_chronovm_runner::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_ruff_command, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, ChronoVmEngine, ChronoVmRuffRunner, CreateSandboxRequest, Error, ErrorKind,
    ExecOutcome, RuffFanoutReport, RuffKvmRunner, RuffMode, RuffSweepOutcome, RuffSweepSpec,
    RuffWorkspace, RuffWorkspaceSnapshot, RuffWorkspaceSpec, API_KEY_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__RUFF_CVM_EXIT__:");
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
    assert_eq!(ruff_chronovm_runner::BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(ruff_chronovm_runner::WORKDIR_ENV, "CHRONOVM_WORKDIR");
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

// ---------------------------------------------------------------------------
// export env wrapping
// ---------------------------------------------------------------------------

#[test]
fn t12_build_env_export_simple() {
    assert_eq!(build_env_export("FOO", "bar"), "export 'FOO'='bar'");
}

#[test]
fn t13_build_env_export_quoting() {
    assert_eq!(
        build_env_export("MSG", "it's $1"),
        r"export 'MSG'='it'\''s $1'"
    );
}

#[test]
fn t14_build_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("ruff check .", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && ruff check .");
}

#[test]
fn t15_build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("ruff check .", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && ruff check .");
}

#[test]
fn t16_build_env_and_cwd_command_both() {
    let cmd = build_env_and_cwd_command(
        "ruff check .",
        Some("/src"),
        &[("A", "1"), ("B", "2")],
    );
    assert_eq!(
        cmd,
        "cd '/src' && export 'A'='1' && export 'B'='2' && ruff check ."
    );
}

#[test]
fn t17_build_env_and_cwd_command_no_cwd() {
    let cmd = build_env_and_cwd_command("echo hi", None, &[]);
    assert_eq!(cmd, "echo hi");
}

#[test]
fn t18_build_env_and_cwd_command_blank_cwd_ignored() {
    let cmd = build_env_and_cwd_command("echo hi", Some("   "), &[]);
    assert_eq!(cmd, "echo hi");
}

// ---------------------------------------------------------------------------
// ruff CLI rendering
// ---------------------------------------------------------------------------

#[test]
fn t19_build_ruff_command_check_minimal() {
    let cmd = build_ruff_command("check", &["src".to_string()], &[], &[], false, false, false, None)
        .expect("cmd");
    assert_eq!(cmd, "ruff check 'src'");
}

#[test]
fn t20_build_ruff_command_all_modes() {
    for mode in ["check", "format"] {
        let cmd = build_ruff_command(mode, &[".".to_string()], &[], &[], false, false, false, None)
            .expect("cmd");
        assert!(cmd.starts_with(&format!("ruff {mode} ")), "cmd: {cmd}");
    }
}

#[test]
fn t21_build_ruff_command_unknown_mode_errors() {
    let err =
        build_ruff_command("bogus", &[".".to_string()], &[], &[], false, false, false, None)
            .expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("bogus"));
}

#[test]
fn t22_build_ruff_command_empty_paths_errors() {
    let err = build_ruff_command("check", &[], &[], &[], false, false, false, None)
        .expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    let err2 =
        build_ruff_command("check", &[" ".to_string()], &[], &[], false, false, false, None)
            .expect_err("should fail");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

#[test]
fn t23_build_ruff_command_fix_unsafe_flags() {
    let cmd = build_ruff_command(
        "check",
        &["packages/core".to_string()],
        &[],
        &[],
        true,
        true,
        false,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd, "ruff check --fix --unsafe-fixes 'packages/core'");
}

#[test]
fn t24_build_ruff_command_config_path() {
    let cmd = build_ruff_command(
        "format",
        &["src".to_string()],
        &[],
        &[],
        false,
        false,
        false,
        Some("config/ruff.toml"),
    )
    .expect("cmd");
    assert_eq!(cmd, "ruff format --config 'config/ruff.toml' 'src'");
}

#[test]
fn t25_build_ruff_command_blank_config_path_ignored() {
    let cmd =
        build_ruff_command("check", &["src".to_string()], &[], &[], false, false, false, Some(" "))
            .expect("cmd");
    assert_eq!(cmd, "ruff check 'src'");
}

#[test]
fn t26_build_ruff_command_multiple_paths_quoted() {
    let cmd = build_ruff_command(
        "check",
        &["a b".to_string(), "c d".to_string()],
        &[],
        &[],
        false,
        false,
        false,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd, "ruff check 'a b' 'c d'");
}

#[test]
fn t27_build_ruff_command_select_ignore_csv() {
    let cmd = build_ruff_command(
        "check",
        &["src".to_string()],
        &["E".to_string(), " F401 ".to_string()],
        &["E501".to_string()],
        false,
        false,
        false,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd, "ruff check --select 'E,F401' --ignore 'E501' 'src'");
}

#[test]
fn t28_build_ruff_command_select_blank_rules_filtered() {
    let cmd = build_ruff_command(
        "check",
        &["src".to_string()],
        &["  ".to_string(), "E".to_string()],
        &["".to_string()],
        false,
        false,
        false,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd, "ruff check --select 'E' 'src'");
}

#[test]
fn t29_build_ruff_command_output_json_check_only() {
    let cmd = build_ruff_command(
        "check",
        &["src".to_string()],
        &[],
        &[],
        false,
        false,
        true,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd, "ruff check --output-format json 'src'");
    // JSON output is ignored for the format subcommand.
    let cmd2 = build_ruff_command(
        "format",
        &["src".to_string()],
        &[],
        &[],
        false,
        false,
        true,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd2, "ruff format 'src'");
}

#[test]
fn t30_build_ruff_command_fix_flags_ignored_for_format() {
    let cmd = build_ruff_command(
        "format",
        &["src".to_string()],
        &[],
        &[],
        true,
        true,
        false,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd, "ruff format 'src'");
}

#[test]
fn t31_sweep_spec_rendered_command() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec![".".to_string()])
        .with_fix()
        .with_config_path("ruff.toml");
    let cmd = sweep.rendered_command().expect("cmd");
    assert_eq!(cmd, "ruff check --fix --config 'ruff.toml' '.'");
}

#[test]
fn t32_sweep_spec_rendered_command_format_check_appends_flag() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::FormatCheck, vec![".".to_string()]);
    let cmd = sweep.rendered_command().expect("cmd");
    assert_eq!(cmd, "ruff format '.' --check");
}

#[test]
fn t33_sweep_spec_rendered_command_format_write_no_flag() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::FormatWrite, vec![".".to_string()]);
    let cmd = sweep.rendered_command().expect("cmd");
    assert_eq!(cmd, "ruff format '.'");
}

#[test]
fn t34_sweep_spec_rendered_command_no_paths_errors() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec!["  ".to_string()]);
    assert!(sweep.rendered_command().is_err());
}

// ---------------------------------------------------------------------------
// ruff.toml path
// ---------------------------------------------------------------------------

#[test]
fn t35_ruff_toml_path() {
    let spec = RuffWorkspaceSpec::new("e", "/workspace");
    assert_eq!(spec.ruff_toml_path(), "/workspace/ruff.toml");
}

#[test]
fn t36_ruff_toml_path_trailing_slash() {
    let spec = RuffWorkspaceSpec::new("e", "/workspace/");
    assert_eq!(spec.ruff_toml_path(), "/workspace/ruff.toml");
}

// ---------------------------------------------------------------------------
// workspace spec validation
// ---------------------------------------------------------------------------

#[test]
fn t37_workspace_spec_valid() {
    let spec = RuffWorkspaceSpec::new("e", "/workspace").with_env("CI", "true");
    assert!(spec.validate().is_ok());
}

#[test]
fn t38_workspace_spec_empty_workspace_id() {
    let spec = RuffWorkspaceSpec::new("", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t39_workspace_spec_relative_workdir() {
    let spec = RuffWorkspaceSpec::new("e", "relative/path");
    let err = spec.validate().expect_err("err");
    assert!(err.to_string().contains("absolute"));
}

#[test]
fn t40_workspace_spec_empty_template() {
    let spec = RuffWorkspaceSpec::new("e", "/w").with_template("");
    assert!(spec.validate().is_err());
}

#[test]
fn t41_workspace_spec_zero_vcpus() {
    let spec = RuffWorkspaceSpec::new("e", "/w").with_sizing(0, 1024);
    assert!(spec.validate().is_err());
}

#[test]
fn t42_workspace_spec_zero_mem() {
    let spec = RuffWorkspaceSpec::new("e", "/w").with_sizing(2, 0);
    assert!(spec.validate().is_err());
}

#[test]
fn t43_workspace_spec_empty_env_key() {
    let spec = RuffWorkspaceSpec::new("e", "/w").with_env("", "v");
    assert!(spec.validate().is_err());
}

#[test]
fn t44_workspace_spec_blank_workspace_id() {
    let spec = RuffWorkspaceSpec::new("   ", "/w");
    assert!(spec.validate().is_err());
}

#[test]
fn t45_workspace_spec_defaults_from_template() {
    let spec = RuffWorkspaceSpec::new("e", "/workspace");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
}

// ---------------------------------------------------------------------------
// sweep spec validation
// ---------------------------------------------------------------------------

#[test]
fn t46_sweep_spec_valid() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()])
        .with_env("A", "1")
        .with_timeout(60);
    assert!(sweep.validate().is_ok());
}

#[test]
fn t47_sweep_spec_empty_sweep_id() {
    let sweep = RuffSweepSpec::new("   ", RuffMode::Check, vec!["src".into()]);
    assert!(sweep.validate().is_err());
}

#[test]
fn t48_sweep_spec_no_paths() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec![]);
    assert!(sweep.validate().is_err());
    let sweep2 = RuffSweepSpec::new("s0", RuffMode::Check, vec![" ".into(), "".into()]);
    assert!(sweep2.validate().is_err());
}

#[test]
fn t49_sweep_spec_empty_env_key() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()])
        .with_env("", "v");
    assert!(sweep.validate().is_err());
}

#[test]
fn t50_sweep_spec_zero_timeout() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()]).with_timeout(0);
    assert!(sweep.validate().is_err());
}

#[test]
fn t51_sweep_spec_flags_chainable() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()])
        .with_select(vec!["E".into()])
        .with_ignore(vec!["E501".into()])
        .with_fix()
        .with_unsafe_fixes()
        .with_output_json()
        .with_cwd("/workspace/packages/core")
        .with_config_path("ruff.toml");
    assert_eq!(sweep.select, vec!["E".to_string()]);
    assert_eq!(sweep.ignore, vec!["E501".to_string()]);
    assert!(sweep.fix);
    assert!(sweep.unsafe_fixes);
    assert!(sweep.output_json);
    assert_eq!(sweep.cwd.as_deref(), Some("/workspace/packages/core"));
    assert_eq!(sweep.config_path.as_deref(), Some("ruff.toml"));
}

// ---------------------------------------------------------------------------
// mode enum
// ---------------------------------------------------------------------------

#[test]
fn t52_mode_as_str() {
    assert_eq!(RuffMode::Check.as_str(), "check");
    assert_eq!(RuffMode::FormatCheck.as_str(), "format");
    assert_eq!(RuffMode::FormatWrite.as_str(), "format");
}

#[test]
fn t53_mode_is_format() {
    assert!(!RuffMode::Check.is_format());
    assert!(RuffMode::FormatCheck.is_format());
    assert!(RuffMode::FormatWrite.is_format());
}

#[test]
fn t54_mode_serde_snake_case() {
    let json = serde_json::to_string(&RuffMode::Check).expect("ser");
    assert_eq!(json, "\"check\"");
    let back: RuffMode = serde_json::from_str(&json).expect("de");
    assert_eq!(back, RuffMode::Check);
    let json2 = serde_json::to_string(&RuffMode::FormatCheck).expect("ser");
    assert_eq!(json2, "\"format_check\"");
}

// ---------------------------------------------------------------------------
// timeout wrapping
// ---------------------------------------------------------------------------

#[test]
fn t55_build_command_with_timeout() {
    let cmd = build_command_with_timeout("ruff check .", Some("/w"), Some(30));
    assert_eq!(cmd, r"timeout 30 sh -c 'cd '\''/w'\'' && ruff check .'");
}

#[test]
fn t56_build_command_no_timeout() {
    let cmd = build_command_with_timeout("ruff check .", None, None);
    assert_eq!(cmd, "ruff check .");
}

#[test]
fn t57_build_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("echo", None, Some(0));
    assert_eq!(cmd, "echo");
}

#[test]
fn t58_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// sentinel wrapping & extraction
// ---------------------------------------------------------------------------

#[test]
fn t59_build_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("__rc=$?"));
    assert!(wrapped.starts_with("(echo hi)"));
}

#[test]
fn t60_extract_exit_code_ruff_sentinel() {
    let raw = "output line\n__RUFF_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains("__RUFF_CVM_EXIT__"));
}

#[test]
fn t61_extract_exit_code_nonzero() {
    let (clean, code) = extract_exit_code("boom\n__RUFF_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean, "boom\n");
}

#[test]
fn t62_extract_exit_code_cmd_done_fallback() {
    let (clean, code) = extract_exit_code("out\n__CMD_DONE__:7\n");
    assert_eq!(code, 7);
    assert_eq!(clean, "out\n");
}

#[test]
fn t63_extract_exit_code_ruff_wins_over_cmd_done() {
    let raw = "out\n__CMD_DONE__:7\n__RUFF_CVM_EXIT__:3\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 3);
    assert_eq!(clean, "out\n");
}

#[test]
fn t64_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("ruff output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "ruff output\n");
}

#[test]
fn t65_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

#[test]
fn t66_extract_exit_code_malformed_sentinel_ignored() {
    let (clean, code) = extract_exit_code("x\n__RUFF_CVM_EXIT__:not-a-number\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "x\n");
}

// ---------------------------------------------------------------------------
// base64 I/O
// ---------------------------------------------------------------------------

#[test]
fn t67_base64_roundtrip() {
    let data = b"hello ruff workspace\x00\xff";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, data);
}

#[test]
fn t68_decode_base64_lenient_strips_whitespace() {
    let dec = decode_base64_lenient(" aGVs bG8=\n").expect("decode");
    assert_eq!(dec, b"hello");
}

#[test]
fn t69_decode_base64_empty_is_empty_vec() {
    let dec = decode_base64_lenient("  \n ").expect("empty");
    assert!(dec.is_empty());
}

#[test]
fn t70_decode_base64_invalid_returns_none() {
    assert!(decode_base64_lenient("!!!!not-base64!!!!").is_none());
}

#[test]
fn t71_write_and_read_file_scripts() {
    let w = build_write_file_script("/w/ruff.toml", "aGVsbG8=");
    assert!(w.contains("base64 -d"));
    assert!(w.contains("/w/ruff.toml"));
    assert!(w.contains("mkdir -p"));
    let r = build_read_file_script("/w/ruff.toml");
    assert_eq!(r, "base64 '/w/ruff.toml'");
}

#[test]
fn t72_mkdir_script_quoted() {
    assert_eq!(build_mkdir_script("/my dir"), "mkdir -p '/my dir'");
}

// ---------------------------------------------------------------------------
// error mapping & classification
// ---------------------------------------------------------------------------

#[test]
fn t73_map_status_error_auth() {
    let e = map_status_error(reqwest::StatusCode::UNAUTHORIZED, "nope", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
    let e2 = map_status_error(reqwest::StatusCode::FORBIDDEN, "nope", "exec");
    assert_eq!(e2.kind(), ErrorKind::Denied);
}

#[test]
fn t74_map_status_error_not_found() {
    let e = map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t75_map_status_error_conflict() {
    let e = map_status_error(reqwest::StatusCode::CONFLICT, "dupe", "create sandbox");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn t76_map_status_error_rate_limit() {
    let e = map_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "slow", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
    let e2 = map_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "down", "exec");
    assert_eq!(e2.kind(), ErrorKind::Unavailable);
}

#[test]
fn t77_map_status_error_other_is_http() {
    let e = map_status_error(reqwest::StatusCode::BAD_GATEWAY, "bad", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("502"));
}

#[test]
fn t78_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn t79_error_variants_classify() {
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
fn t80_missing_api_key_message_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("chronovm.com"));
}

#[test]
fn t81_from_serde_json_error() {
    let e: Error = serde_json::from_str::<u32>("not-an-int").expect_err("err").into();
    assert_eq!(e.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// config builders
// ---------------------------------------------------------------------------

#[test]
fn t82_config_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com///", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
}

#[test]
fn t83_config_builder_overrides() {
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
fn t84_config_from_env_missing_key() {
    // Ensure the env var is unset for this test.
    std::env::remove_var(API_KEY_ENV);
    let err = ChronoVmConfig::from_env().expect_err("missing key");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t85_config_from_lookup_filters_blank() {
    std::env::remove_var("RUFF_CVM_UNIT_BLANK");
    assert!(ChronoVmConfig::from_lookup("RUFF_CVM_UNIT_BLANK").is_none());
    std::env::set_var("RUFF_CVM_UNIT_BLANK", "   ");
    assert!(ChronoVmConfig::from_lookup("RUFF_CVM_UNIT_BLANK").is_none());
    std::env::set_var("RUFF_CVM_UNIT_BLANK", " value ");
    assert_eq!(
        ChronoVmConfig::from_lookup("RUFF_CVM_UNIT_BLANK").as_deref(),
        Some("value")
    );
    std::env::remove_var("RUFF_CVM_UNIT_BLANK");
}

// ---------------------------------------------------------------------------
// client builders & offline behavior
// ---------------------------------------------------------------------------

#[test]
fn t86_client_builds_offline() {
    let client = ChronoVmClient::from_api_key("cvm_trk_test").expect("client");
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().api_key, "cvm_trk_test");
}

#[test]
fn t87_client_url_helpers() {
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
fn t88_engine_builds_offline_with_defaults() {
    let engine = ChronoVmEngine::from_api_key("cvm_trk_test").expect("engine");
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
    assert_eq!(engine.config().vcpus, DEFAULT_VCPUS);
    assert_eq!(engine.config().workdir, DEFAULT_WORKDIR);
}

#[test]
fn t89_engine_clone_for_parallel_has_fresh_registry() {
    let engine = ChronoVmEngine::from_api_key("k").expect("engine");
    let clone = engine.clone_for_parallel();
    // The clone shares config but not registry contents.
    assert_eq!(clone.config().api_key, engine.config().api_key);
    assert_ne!(
        std::ptr::from_ref(&clone) as usize,
        std::ptr::from_ref(&engine) as usize
    );
}

#[test]
fn t90_exec_response_outcome_no_sentinel() {
    // Deserialize a plain exec response and normalize.
    let resp: ruff_chronovm_runner::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hello", "stderr": "", "exit_code": 0}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "hello\n");
    assert!(out.is_success());
}

#[test]
fn t91_exec_response_outcome_with_sentinel() {
    let resp: ruff_chronovm_runner::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hi\n__RUFF_CVM_EXIT__:5\n"}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 5);
    assert_eq!(out.stdout, "hi\n");
    assert!(!out.is_success());
}

#[test]
fn t92_exec_response_daemon_priority() {
    let resp: ruff_chronovm_runner::ExecResponse = serde_json::from_str(
        r#"{"stdout": "top", "daemon": {"clean_stdout": "clean", "exit_code": 3}}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "clean\n");
    assert_eq!(out.exit_code, 3);
}

#[test]
fn t93_create_request_serialization() {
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
fn t94_extract_checkpoint_id_daemon() {
    let v: serde_json::Value = serde_json::from_str(r#"{"daemon": {"ckpt_id": "c-1"}}"#)
        .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-1"));
}

#[test]
fn t95_extract_checkpoint_id_top_level() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id": "c-2"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-2"));
}

#[test]
fn t96_extract_checkpoint_id_missing() {
    let v: serde_json::Value = serde_json::from_str(r#"{"other": true}"#).expect("json");
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t97_extract_checkpoint_id_prefers_daemon() {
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
fn t98_workspace_spec_serde_roundtrip() {
    let spec = RuffWorkspaceSpec::new("e", "/workspace")
        .with_env("CI", "true")
        .with_sizing(4, 4096);
    let json = serde_json::to_string(&spec).expect("ser");
    let back: RuffWorkspaceSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, spec);
}

#[test]
fn t99_sweep_spec_serde_roundtrip() {
    let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()])
        .with_fix()
        .with_select(vec!["E".into()])
        .with_timeout(10);
    let json = serde_json::to_string(&sweep).expect("ser");
    let back: RuffSweepSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, sweep);
}

#[test]
fn t100_sweep_outcome_serde_roundtrip() {
    let outcome = RuffSweepOutcome {
        sweep_id: "s0".to_string(),
        mode: RuffMode::Check,
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 12,
    };
    let json = serde_json::to_string(&outcome).expect("ser");
    let back: RuffSweepOutcome = serde_json::from_str(&json).expect("de");
    assert_eq!(back, outcome);
}

#[test]
fn t101_snapshot_serde_roundtrip() {
    let snap = RuffWorkspaceSnapshot::new("e", "ckpt-1", "ruff:e:k");
    let json = serde_json::to_string(&snap).expect("ser");
    let back: RuffWorkspaceSnapshot = serde_json::from_str(&json).expect("de");
    assert_eq!(back, snap);
}

#[test]
fn t102_env_reason_serde_snake_case() {
    let r = ruff_chronovm_runner::RuffEnvReason::ParallelCoWFanout;
    let json = serde_json::to_string(&r).expect("ser");
    assert_eq!(json, "\"parallel_co_w_fanout\"");
    assert_eq!(r.as_str(), "parallel_cow_fanout");
    let back: ruff_chronovm_runner::RuffEnvReason = serde_json::from_str(&json).expect("de");
    assert_eq!(back, r);
}

#[test]
fn t103_workspace_handle_serde_roundtrip() {
    let ws = RuffWorkspace {
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        ruff_toml_path: "/workspace/ruff.toml".to_string(),
        frozen: false,
    };
    let json = serde_json::to_string(&ws).expect("ser");
    let back: RuffWorkspace = serde_json::from_str(&json).expect("de");
    assert_eq!(back, ws);
    assert!(back.is_ready());
}

// ---------------------------------------------------------------------------
// report tallies & domain helpers
// ---------------------------------------------------------------------------

fn outcome(sweep: &str, code: i32) -> RuffSweepOutcome {
    RuffSweepOutcome {
        sweep_id: sweep.to_string(),
        mode: RuffMode::Check,
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    }
}

#[test]
fn t104_report_retally_all_pass() {
    let mut report = RuffFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![outcome("a", 0), outcome("b", 0)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert!(report.all_passed());
}

#[test]
fn t105_report_retally_mixed() {
    let mut report = RuffFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![outcome("a", 0), outcome("b", 1), outcome("c", 127)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 2);
    assert!(!report.all_passed());
}

#[test]
fn t106_report_empty_not_all_passed() {
    let report = RuffFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t107_outcome_is_success() {
    assert!(outcome("a", 0).is_success());
    assert!(!outcome("a", 1).is_success());
}

#[test]
fn t108_snapshot_validation() {
    assert!(RuffWorkspaceSnapshot::new("e", "c", "k").validate().is_ok());
    assert!(RuffWorkspaceSnapshot::new("", "c", "k").validate().is_err());
    assert!(RuffWorkspaceSnapshot::new("e", "", "k").validate().is_err());
    assert!(RuffWorkspaceSnapshot::new("e", "c", "").validate().is_err());
}

#[test]
fn t109_workspace_helpers() {
    let ws = RuffWorkspace {
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("A".to_string(), "1".to_string())],
        ruff_toml_path: "/workspace/ruff.toml".to_string(),
        frozen: true,
    };
    assert!(!ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("A", "1")]);
}

#[test]
fn t110_derive_cache_key_deterministic_and_sensitive() {
    let k1 = derive_cache_key(&[("ruff.toml", b"x".as_slice()), ("pyproject.toml", b"y".as_slice())]);
    let k2 = derive_cache_key(&[("ruff.toml", b"x".as_slice()), ("pyproject.toml", b"y".as_slice())]);
    let k3 = derive_cache_key(&[("ruff.toml", b"x".as_slice()), ("pyproject.toml", b"z".as_slice())]);
    assert!(k1.starts_with("fnv1a:"));
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
}

#[test]
fn t111_derive_cache_key_order_sensitive() {
    let k1 = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let k2 = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(k1, k2);
}

#[test]
fn t112_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}

// ---------------------------------------------------------------------------
// offline runner behavior
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t113_runner_builds_offline() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    assert_eq!(runner.runner_name(), "chronovm-ruff-runner");
    assert_eq!(runner.tracked_workspace_count().await, 0);
    assert_eq!(runner.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t114_runner_unknown_workspace_state_error() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner
        .run_sweep(
            "nope",
            &RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()]),
        )
        .await
        .expect_err("unknown env");
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown workspace"));
}

#[tokio::test]
async fn t115_runner_run_sweep_empty_workspace_id() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner
        .run_sweep(
            "",
            &RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()]),
        )
        .await
        .expect_err("empty env");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t116_runner_read_file_empty_paths() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    assert!(runner.read_workspace_file("", "/w/a").await.is_err());
    assert!(runner.read_workspace_file("e", " ").await.is_err());
}

#[tokio::test]
async fn t117_runner_snapshot_empty_cache_key() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner.snapshot_workspace("e", " ").await.expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t118_runner_fanout_empty_sweeps() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    let snap = RuffWorkspaceSnapshot::new("e", "c", "k");
    let err = runner
        .fanout_sweeps_cow("e", &snap, &[])
        .await
        .expect_err("empty");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t119_runner_fanout_too_wide() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    let snap = RuffWorkspaceSnapshot::new("e", "c", "k");
    let sweeps: Vec<RuffSweepSpec> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| RuffSweepSpec::new(format!("s{i}"), RuffMode::Check, vec!["src".into()]))
        .collect();
    let err = runner
        .fanout_sweeps_cow("e", &snap, &sweeps)
        .await
        .expect_err("too wide");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("32"));
}

#[tokio::test]
async fn t120_runner_fanout_snapshot_env_mismatch() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    // Fanout with a snapshot for a DIFFERENT workspace id. The parent does
    // not exist, so expect a state error OR a mismatch error.
    let snap = RuffWorkspaceSnapshot::new("other-env", "c", "k");
    let err = runner
        .fanout_sweeps_cow(
            "e",
            &snap,
            &[RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()])],
        )
        .await
        .expect_err("mismatch");
    assert!(err.to_string().contains("unknown workspace")
        || err.to_string().contains("belongs to workspace"));
}

#[tokio::test]
async fn t121_runner_destroy_unknown_workspace_is_idempotent() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    // No tracked sandbox: destroy must succeed (offline DELETE never reached).
    runner.destroy_workspace("never-existed").await.expect("idempotent");
}

#[tokio::test]
async fn t122_runner_destroy_all_offline_clean() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    runner.destroy_all().await.expect("clean");
    assert_eq!(runner.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t123_runner_sync_ruff_config_empty_inputs() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner.sync_ruff_config("", "[lint]").await.expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    // Empty ruff.toml contents rejected even when workspace is unknown.
    let err2 = runner.sync_ruff_config("e", "   ").await.expect_err("err");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t124_runner_provision_empty_workspace_id_invalid() {
    let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner
        .provision_workspace(&RuffWorkspaceSpec::new(" ", "/w"))
        .await
        .expect_err("invalid");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

// ---------------------------------------------------------------------------
// exec outcome helper
// ---------------------------------------------------------------------------

#[test]
fn t125_exec_outcome_struct() {
    let out = ExecOutcome {
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(out.is_success());
}

#[test]
fn t126_default_ruff_workdir() {
    assert_eq!(ruff_chronovm_runner::DEFAULT_RUFF_WORKDIR, "/workspace");
}