//! Comprehensive unit tests for the ratatui ChronoVM harness crate.

use ratatui_chronovm_harness::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_tui_snapshot_command, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, derive_cache_key, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, ChronoVmEngine, ChronoVmRatatuiHarness,
    CreateSandboxRequest, Error, ErrorKind, ExecOutcome, RatatuiEnvReason, RatatuiKvmHarness,
    RatatuiWorkspace, RatatuiWorkspaceSnapshot, RatatuiWorkspaceSpec, TerminalColorProfile,
    TuiMatrixReport, TuiSnapshotOutcome, TuiSnapshotSpec, API_KEY_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE,
};

use std::sync::Arc;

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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__RATTUI_CVM_EXIT__:");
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
    assert_eq!(ratatui_chronovm_harness::BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(ratatui_chronovm_harness::WORKDIR_ENV, "CHRONOVM_WORKDIR");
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
    assert_eq!(shell_quote("a\nb"), "'a\nb'");
}

#[test]
fn t12_shell_quote_backtick_literal() {
    assert_eq!(shell_quote("`id`"), "'`id`'");
}

#[test]
fn t13_build_env_export_basic() {
    assert_eq!(build_env_export("CI", "true"), "export 'CI'='true'");
}

#[test]
fn t14_build_env_export_quotes_value() {
    assert_eq!(
        build_env_export("MSG", "it's here"),
        r"export 'MSG'='it'\''s here'"
    );
}

#[test]
fn t15_build_env_and_cwd_command_with_cwd() {
    let out = build_env_and_cwd_command("run", Some("/workspace"), &[]);
    assert_eq!(out, "cd '/workspace' && run");
}

#[test]
fn t16_build_env_and_cwd_command_with_env() {
    let out = build_env_and_cwd_command("run", None, &[("CI", "true")]);
    assert_eq!(out, "export 'CI'='true' && run");
}

#[test]
fn t17_build_env_and_cwd_command_joined() {
    let out = build_env_and_cwd_command("run", Some("/w"), &[("A", "1")]);
    assert_eq!(out, "cd '/w' && export 'A'='1' && run");
}

#[test]
fn t18_build_env_and_cwd_command_empty_cwd_skipped() {
    let out = build_env_and_cwd_command("run", Some("  "), &[]);
    assert_eq!(out, "run");
}

#[test]
fn t19_build_command_with_timeout() {
    let out = build_command_with_timeout("run", None, Some(30));
    assert_eq!(out, "timeout 30 sh -c 'run'");
}

#[test]
fn t20_build_command_with_timeout_cwd() {
    let out = build_command_with_timeout("run", Some("/w"), Some(5));
    assert!(out.starts_with("timeout 5 sh -c "), "was: {out}");
    assert_eq!(
        out,
        format!("timeout 5 sh -c {}", shell_quote("cd '/w' && run"))
    );
}

#[test]
fn t21_build_command_zero_timeout_skipped() {
    let out = build_command_with_timeout("run", None, Some(0));
    assert_eq!(out, "run");
}

#[test]
fn t22_build_wrapped_command_contains_sentinel() {
    let out = build_wrapped_command("run");
    assert!(out.contains(EXIT_SENTINEL_PREFIX), "was: {out}");
    assert!(out.starts_with("(run)"));
    assert!(out.contains("__rc=$?"));
}

#[test]
fn t23_build_mkdir_script() {
    assert_eq!(build_mkdir_script("/workspace"), "mkdir -p '/workspace'");
}

#[test]
fn t24_build_write_file_script() {
    let out = build_write_file_script("/w/f.txt", "aGk=");
    assert!(out.contains("mkdir -p \"$(dirname '/w/f.txt')\""));
    assert!(out.contains("printf '%s' 'aGk='"));
    assert!(out.contains("base64 -d > '/w/f.txt'"));
}

#[test]
fn t25_build_read_file_script() {
    assert_eq!(build_read_file_script("/w/f.txt"), "base64 '/w/f.txt'");
}

// ---------------------------------------------------------------------------
// base64 helpers
// ---------------------------------------------------------------------------

#[test]
fn t26_base64_roundtrip() {
    let data = b"hello ratatui";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc).unwrap_or_default();
    assert_eq!(dec, data);
}

#[test]
fn t27_decode_empty_is_empty_vec() {
    let dec = decode_base64_lenient("");
    assert_eq!(dec, Some(Vec::new()));
}

#[test]
fn t28_decode_strips_whitespace() {
    let dec = decode_base64_lenient("aGk=\n");
    assert_eq!(dec, Some(b"hi".to_vec()));
}

#[test]
fn t29_decode_invalid_returns_none() {
    assert_eq!(decode_base64_lenient("not!!base64"), None);
}

#[test]
fn t30_encode_empty_string() {
    assert_eq!(encode_base64(b""), "");
}

// ---------------------------------------------------------------------------
// exit sentinel extraction
// ---------------------------------------------------------------------------

#[test]
fn t31_extract_exit_code_sentinel() {
    let raw = "some output\n__RATTUI_CVM_EXIT__:3\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 3);
    assert_eq!(clean, "some output\n");
}

#[test]
fn t32_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("just output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "just output\n");
}

#[test]
fn t33_extract_exit_code_cmd_done_fallback() {
    let (_, code) = extract_exit_code("__CMD_DONE__:7\n");
    assert_eq!(code, 7);
}

#[test]
fn t34_extract_exit_code_sentinel_wins_over_cmd_done() {
    let (_, code) = extract_exit_code("__CMD_DONE__:7\n__RATTUI_CVM_EXIT__:9\n");
    assert_eq!(code, 9);
}

#[test]
fn t35_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(clean, "");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
}

#[test]
fn t36_extract_exit_code_non_numeric_ignored() {
    let (_, code) = extract_exit_code("__RATTUI_CVM_EXIT__:abc\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
}

#[test]
fn t37_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t38_extract_checkpoint_id_daemon_priority() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"daemon":{"ckpt_id":"d1"},"ckpt_id":"t1"}"#).unwrap_or_default();
    assert_eq!(extract_checkpoint_id(&v), Some("d1".to_string()));
}

#[test]
fn t39_extract_checkpoint_id_top_level_fallback() {
    let v: serde_json::Value = serde_json::from_str(r#"{"checkpoint_id":"top"}"#).unwrap_or_default();
    assert_eq!(extract_checkpoint_id(&v), Some("top".to_string()));
}

#[test]
fn t40_extract_checkpoint_id_none() {
    let v: serde_json::Value = serde_json::from_str(r#"{"other":1}"#).unwrap_or_default();
    assert_eq!(extract_checkpoint_id(&v), None);
}

// ---------------------------------------------------------------------------
// config
// ---------------------------------------------------------------------------

#[test]
fn t41_config_new_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://example.com/", "key");
    assert_eq!(cfg.base_url, "https://example.com");
}

#[test]
fn t42_config_new_defaults() {
    let cfg = ChronoVmConfig::new("https://example.com", "key");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(cfg.workdir, DEFAULT_WORKDIR);
}

#[test]
fn t43_config_from_env_missing_key() {
    // SAFETY of test: unset the key for this process only.
    std::env::remove_var(API_KEY_ENV);
    let res = ChronoVmConfig::from_env();
    assert!(matches!(res, Err(Error::MissingApiKey)));
}

#[test]
fn t44_config_builders_chain() {
    let cfg = ChronoVmConfig::new("https://example.com", "key")
        .with_template("t")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workdir("/w");
    assert_eq!(cfg.template, "t");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/w");
}

#[test]
fn t45_client_from_api_key() -> Result<(), Error> {
    let client = ChronoVmClient::from_api_key("key")?;
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().api_key, "key");
    Ok(())
}

#[test]
fn t46_client_urls() -> Result<(), Error> {
    let client = ChronoVmClient::from_api_key("key")?;
    assert_eq!(client.collection_url("/edge/v1/sandboxes"), "https://chronovm.com/edge/v1/sandboxes");
    assert_eq!(
        client.sandbox_subpath("sb-1", "/sleep"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/sleep"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "wake"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/wake"
    );
    Ok(())
}

#[test]
fn t47_create_sandbox_request_serializes() {
    let req = CreateSandboxRequest {
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let v = serde_json::to_value(&req).unwrap_or_default();
    assert_eq!(v["template"], "coding-agent");
    assert_eq!(v["vcpus"], 2);
    assert_eq!(v["mem_mib"], 2048);
}

// ---------------------------------------------------------------------------
// error taxonomy
// ---------------------------------------------------------------------------

#[test]
fn t48_error_kind_classification() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
    assert_eq!(
        Error::Process("x".into()).kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::State("x".into()).kind(),
        ErrorKind::Failed
    );
}

#[test]
fn t49_error_display_messages() {
    let e = Error::Invalid("bad field".into());
    assert_eq!(e.to_string(), "invalid: bad field");
    let e = Error::MissingApiKey;
    assert!(e.to_string().contains(API_KEY_ENV));
    let e = Error::Http {
        operation: "exec",
        message: "boom".into(),
    };
    assert_eq!(e.to_string(), "ChronoVM exec failed: boom");
}

#[test]
fn t50_error_kind_display() {
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
}

#[test]
fn t51_map_status_error_variants() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(401).unwrap_or_default(), "", "op"),
        Error::Denied(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(404).unwrap_or_default(), "", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(409).unwrap_or_default(), "", "op"),
        Error::Invalid(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(429).unwrap_or_default(), "", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(500).unwrap_or_default(), "", "op"),
        Error::Http { .. }
    ));
}

// ---------------------------------------------------------------------------
// TerminalColorProfile
// ---------------------------------------------------------------------------

#[test]
fn t52_color_profile_term_mapping() {
    assert_eq!(TerminalColorProfile::Mono.term(), "dumb");
    assert_eq!(TerminalColorProfile::Ansi16.term(), "xterm");
    assert_eq!(TerminalColorProfile::Ansi256.term(), "xterm-256color");
    assert_eq!(TerminalColorProfile::TrueColor.term(), "xterm-256color");
}

#[test]
fn t53_color_profile_colorterm_mapping() {
    assert_eq!(TerminalColorProfile::TrueColor.colorterm(), Some("truecolor"));
    assert_eq!(TerminalColorProfile::Mono.colorterm(), None);
    assert_eq!(TerminalColorProfile::Ansi16.colorterm(), None);
    assert_eq!(TerminalColorProfile::Ansi256.colorterm(), None);
}

#[test]
fn t54_color_profile_as_str() {
    assert_eq!(TerminalColorProfile::Mono.as_str(), "mono");
    assert_eq!(TerminalColorProfile::Ansi16.as_str(), "ansi16");
    assert_eq!(TerminalColorProfile::Ansi256.as_str(), "ansi256");
    assert_eq!(TerminalColorProfile::TrueColor.as_str(), "truecolor");
}

#[test]
fn t55_color_profile_serde_roundtrip() {
    let v = serde_json::to_string(&TerminalColorProfile::Ansi256).unwrap_or_default();
    assert_eq!(v, "\"ansi256\"");
    let parsed: TerminalColorProfile =
        serde_json::from_str("\"true_color\"").expect("valid json");
    assert_eq!(parsed, TerminalColorProfile::TrueColor);
    let v = serde_json::to_string(&TerminalColorProfile::TrueColor).unwrap_or_default();
    assert_eq!(v, "\"true_color\"");
}

// ---------------------------------------------------------------------------
// RatatuiEnvReason
// ---------------------------------------------------------------------------

#[test]
fn t56_env_reason_as_str() {
    assert_eq!(RatatuiEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(RatatuiEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
}

// ---------------------------------------------------------------------------
// RatatuiWorkspaceSpec
// ---------------------------------------------------------------------------

#[test]
fn t57_workspace_spec_defaults() {
    let spec = RatatuiWorkspaceSpec::new("ws-1", "/workspace");
    assert_eq!(spec.workspace_id, "ws-1");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
    assert!(spec.validate().is_ok());
}

#[test]
fn t58_workspace_spec_validation_errors() {
    assert!(RatatuiWorkspaceSpec::new("  ", "/workspace").validate().is_err());
    assert!(RatatuiWorkspaceSpec::new("ws", "relative").validate().is_err());
    assert!(RatatuiWorkspaceSpec::new("ws", "/w")
        .with_template(" ")
        .validate()
        .is_err());
    assert!(RatatuiWorkspaceSpec::new("ws", "/w")
        .with_sizing(0, 2048)
        .validate()
        .is_err());
    assert!(RatatuiWorkspaceSpec::new("ws", "/w")
        .with_sizing(2, 0)
        .validate()
        .is_err());
    assert!(RatatuiWorkspaceSpec::new("ws", "/w")
        .with_env(" ", "v")
        .validate()
        .is_err());
}

#[test]
fn t59_workspace_spec_builders() {
    let spec = RatatuiWorkspaceSpec::new("ws", "/workspace")
        .with_template("custom")
        .with_sizing(4, 4096)
        .with_env("CI", "true");
    assert_eq!(spec.template, "custom");
    assert_eq!(spec.vcpus, 4);
    assert_eq!(spec.mem_mib, 4096);
    assert_eq!(spec.env_vars.len(), 1);
}

// ---------------------------------------------------------------------------
// TuiSnapshotSpec
// ---------------------------------------------------------------------------

#[test]
fn t60_scenario_spec_defaults() {
    let s = TuiSnapshotSpec::new("sc-0", "/usr/local/bin/ratatui-demo", "/workspace/snap.txt");
    assert_eq!(s.cols, 80);
    assert_eq!(s.rows, 24);
    assert_eq!(s.color_profile, TerminalColorProfile::Ansi16);
    assert!(s.keystrokes.is_empty());
    assert!(s.cwd.is_none());
    assert!(s.env.is_empty());
    assert!(s.timeout_secs.is_none());
    assert!(s.validate().is_ok());
}

#[test]
fn t61_scenario_spec_validation_errors() {
    assert!(TuiSnapshotSpec::new(" ", "demo", "/o").validate().is_err());
    assert!(TuiSnapshotSpec::new("sc", " ", "/o").validate().is_err());
    assert!(TuiSnapshotSpec::new("sc", "demo", " ").validate().is_err());
    assert!(TuiSnapshotSpec::new("sc", "demo", "/o").with_size(0, 24).validate().is_err());
    assert!(TuiSnapshotSpec::new("sc", "demo", "/o").with_size(80, 0).validate().is_err());
    assert!(TuiSnapshotSpec::new("sc", "demo", "/o")
        .with_env("", "v")
        .validate()
        .is_err());
    assert!(TuiSnapshotSpec::new("sc", "demo", "/o")
        .with_timeout(0)
        .validate()
        .is_err());
}

#[test]
fn t62_scenario_spec_builders() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/o")
        .with_size(120, 40)
        .with_color_profile(TerminalColorProfile::Mono)
        .with_keystrokes(vec!["q".into()])
        .with_cwd("/w")
        .with_env("RUST_LOG", "info")
        .with_timeout(60);
    assert_eq!(s.cols, 120);
    assert_eq!(s.rows, 40);
    assert_eq!(s.color_profile, TerminalColorProfile::Mono);
    assert_eq!(s.keystrokes, vec!["q".to_string()]);
    assert_eq!(s.cwd.as_deref(), Some("/w"));
    assert_eq!(s.env.len(), 1);
    assert_eq!(s.timeout_secs, Some(60));
}

#[test]
fn t63_rendered_command_sets_terminal_size_env() {
    let s = TuiSnapshotSpec::new("sc", "/usr/local/bin/ratatui-demo", "/workspace/snap.txt")
        .with_size(100, 30);
    let cmd = build_tui_snapshot_command(&s).unwrap_or_default();
    assert!(cmd.contains("COLUMNS=100"), "was: {cmd}");
    assert!(cmd.contains("LINES=30"), "was: {cmd}");
}

#[test]
fn t64_rendered_command_sets_term_for_profile() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/o").with_color_profile(TerminalColorProfile::Ansi256);
    let cmd = build_tui_snapshot_command(&s).unwrap_or_default();
    assert!(cmd.contains("TERM='xterm-256color'"), "was: {cmd}");
    assert!(!cmd.contains("COLORTERM"), "was: {cmd}");
}

#[test]
fn t65_rendered_command_truecolor_sets_colorterm() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/o").with_color_profile(TerminalColorProfile::TrueColor);
    let cmd = build_tui_snapshot_command(&s).unwrap_or_default();
    assert!(cmd.contains("COLORTERM='truecolor'"), "was: {cmd}");
}

#[test]
fn t66_rendered_command_mono_uses_dumb_term() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/o").with_color_profile(TerminalColorProfile::Mono);
    let cmd = build_tui_snapshot_command(&s).unwrap_or_default();
    assert!(cmd.contains("TERM='dumb'"), "was: {cmd}");
}

#[test]
fn t67_rendered_command_quotes_snapshot_out() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/workspace/out dir/snap.txt");
    let cmd = build_tui_snapshot_command(&s).unwrap_or_default();
    assert!(cmd.contains("'/workspace/out dir/snap.txt'"), "was: {cmd}");
}

#[test]
fn t68_rendered_command_keystroke_replay() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/o").with_keystrokes(vec!["q".into(), "\u{1b}".into()]);
    let cmd = build_tui_snapshot_command(&s).unwrap_or_default();
    assert!(cmd.contains(r"printf '%b' 'q' | demo >> '/o' 2>&1"), "was: {cmd}");
    // printf '%b' re-interprets escape sequences like \x1b / \u{1b} itself.
    let esc_line = "printf '%b' '\u{1b}' | demo >> '/o' 2>&1";
    assert!(cmd.contains(esc_line), "was: {cmd}");
}

#[test]
fn t69_rendered_command_no_keystrokes_direct_run() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/o");
    let cmd = build_tui_snapshot_command(&s).unwrap_or_default();
    assert!(cmd.contains("demo > '/o' 2>&1"), "was: {cmd}");
    assert!(!cmd.contains("printf"), "was: {cmd}");
}

#[test]
fn t70_rendered_command_creates_parent_dir() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/workspace/nested/deep/snap.txt");
    let cmd = build_tui_snapshot_command(&s).unwrap_or_default();
    assert!(cmd.contains("mkdir -p \"$(dirname '/workspace/nested/deep/snap.txt')\""), "was: {cmd}");
}

#[test]
fn t71_build_tui_snapshot_command_matches_rendered() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/o").with_size(42, 12);
    let a = build_tui_snapshot_command(&s).ok();
    let b = s.rendered_command().ok();
    assert!(a.is_some());
    assert_eq!(a, b);
}

// ---------------------------------------------------------------------------
// outcomes and reports
// ---------------------------------------------------------------------------

#[test]
fn t72_snapshot_outcome_is_success() {
    let outcome = TuiSnapshotOutcome {
        scenario_id: "sc".into(),
        cols: 80,
        rows: 24,
        workspace_id: "ws".into(),
        sandbox_id: "sb".into(),
        snapshot_out: "/o".into(),
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 5,
    };
    assert!(outcome.is_success());
}

#[test]
fn t73_matrix_report_retally() {
    fn mk(ok: bool, id: &str) -> TuiSnapshotOutcome {
        TuiSnapshotOutcome {
            scenario_id: id.into(),
            cols: 80,
            rows: 24,
            workspace_id: "ws".into(),
            sandbox_id: "sb".into(),
            snapshot_out: "/o".into(),
            exit_code: i32::from(!ok),
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: 1,
        }
    }
    let mut report = TuiMatrixReport {
        checkpoint_id: "ckpt".into(),
        outcomes: vec![mk(true, "a"), mk(false, "b"), mk(true, "c")],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 1);
    assert!(!report.all_passed());
}

#[test]
fn t74_matrix_report_all_passed_empty_is_false() {
    let report = TuiMatrixReport {
        checkpoint_id: "ckpt".into(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t75_workspace_helpers() {
    let ws = RatatuiWorkspace {
        workspace_id: "ws".into(),
        sandbox_id: "sb".into(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".into(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("CI".into(), "true".into())],
        frozen: false,
    };
    assert!(ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("CI", "true")]);
}

#[test]
fn t76_snapshot_validate() {
    let snap = RatatuiWorkspaceSnapshot::new("ws", "ckpt", "key");
    assert!(snap.validate().is_ok());
    assert!(RatatuiWorkspaceSnapshot::new(" ", "ckpt", "key").validate().is_err());
    assert!(RatatuiWorkspaceSnapshot::new("ws", " ", "key").validate().is_err());
    assert!(RatatuiWorkspaceSnapshot::new("ws", "ckpt", " ").validate().is_err());
}

#[test]
fn t77_derive_cache_key_deterministic() {
    let a = derive_cache_key(&[("x.rs", b"hi"), ("y.rs", b"there")]);
    let b = derive_cache_key(&[("x.rs", b"hi"), ("y.rs", b"there")]);
    let c = derive_cache_key(&[("x.rs", b"hi")]);
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert!(a.starts_with("fnv1a:"));
}

#[test]
fn t78_derive_cache_key_order_sensitive() {
    let a = derive_cache_key(&[("x", b"1"), ("y", b"2")]);
    let b = derive_cache_key(&[("y", b"2"), ("x", b"1")]);
    assert_ne!(a, b);
}

// ---------------------------------------------------------------------------
// exec response normalization (serde)
// ---------------------------------------------------------------------------

#[test]
fn t79_exec_response_normalization() {
    let raw = r#"{"stdout":"ok\n__RATTUI_CVM_EXIT__:0\n","stderr":""}"#;
    let resp: ratatui_chronovm_harness::ExecResponse =
        serde_json::from_str(raw).expect("valid json");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.stdout, "ok\n");
    assert!(outcome.is_success());
}

#[test]
fn t80_exec_response_daemon_priority() {
    let raw = r#"{"stdout":"top","daemon":{"clean_stdout":"daemon-clean","exit_code":5}}"#;
    let resp: ratatui_chronovm_harness::ExecResponse =
        serde_json::from_str(raw).expect("valid json");
    assert_eq!(resp.raw_stdout(), "daemon-clean");
    assert_eq!(resp.daemon_exit_code(), 5);
}

#[test]
fn t81_exec_response_empty_defaults() {
    let raw = "{}";
    let resp: ratatui_chronovm_harness::ExecResponse =
        serde_json::from_str(raw).expect("valid json");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.stdout, "");
    assert_eq!(outcome.stderr, "");
    assert_eq!(outcome.exit_code, UNKNOWN_EXIT_CODE);
}

// ---------------------------------------------------------------------------
// engine bookkeeping (no network)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t82_engine_register_resolve_unregister() -> Result<(), Error> {
    let engine = ChronoVmEngine::from_api_key("key")?;
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    engine.register_sandbox("ws-1", "sb-abc".into()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(engine.resolve_sandbox_id("ws-1").await, "sb-abc");
    // Unknown names resolve to themselves.
    assert_eq!(engine.resolve_sandbox_id("nope").await, "nope");
    assert_eq!(engine.tracked_sandbox_names().await, vec!["ws-1".to_string()]);
    assert_eq!(engine.unregister_take_sandbox("ws-1").await, Some("sb-abc".into()));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    Ok(())
}

#[tokio::test]
async fn t83_destroy_registered_unknown_is_ok() -> Result<(), Error> {
    let engine = ChronoVmEngine::from_api_key("key")?;
    // No HTTP happens: unregistered name means nothing to destroy.
    engine.destroy_registered_sandbox("ghost").await
}

#[tokio::test]
async fn t84_destroy_all_empty_is_ok() -> Result<(), Error> {
    let engine = ChronoVmEngine::from_api_key("key")?;
    engine.destroy_all_sandboxes().await
}

#[tokio::test]
async fn t85_clone_for_parallel_has_own_registry() -> Result<(), Error> {
    let engine = ChronoVmEngine::from_api_key("key")?;
    engine.register_sandbox("parent", "sb-p".into()).await;
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("branch", "sb-b".into()).await;
    // Parent registry unaffected by clone.
    assert_eq!(engine.tracked_sandbox_names().await, vec!["parent".to_string()]);
    assert_eq!(clone.tracked_sandbox_names().await, vec!["branch".to_string()]);
    Ok(())
}

#[tokio::test]
async fn t86_engine_config_accessor() -> Result<(), Error> {
    let engine = ChronoVmEngine::from_api_key("key")?;
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
    Ok(())
}

// ---------------------------------------------------------------------------
// harness bookkeeping (no network)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t87_harness_name() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    assert_eq!(h.harness_name(), "chronovm-ratatui-harness");
    Ok(())
}

#[tokio::test]
async fn t88_unknown_workspace_errors() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    assert!(h.get_workspace("ghost").await.is_none());
    assert_eq!(h.tracked_workspace_count().await, 0);
    let res = h
        .run_scenario("ghost", &TuiSnapshotSpec::new("sc", "demo", "/o"))
        .await;
    assert!(matches!(res, Err(Error::State(_))));
    Ok(())
}

#[tokio::test]
async fn t89_run_scenario_empty_workspace_id_invalid() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    let err = h
        .run_scenario(" ", &TuiSnapshotSpec::new("sc", "demo", "/o"))
        .await
        .expect_err("invalid workspace id");
    assert!(matches!(err, Error::Invalid(_)));
    Ok(())
}

#[tokio::test]
async fn t90_snapshot_empty_args_invalid() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    let e1 = h.snapshot_build_workspace(" ", "k").await.expect_err("empty workspace id");
    let e2 = h.snapshot_build_workspace("ws", " ").await.expect_err("empty cache key");
    assert!(matches!(e1, Error::Invalid(_)));
    assert!(matches!(e2, Error::Invalid(_)));
    Ok(())
}

#[tokio::test]
async fn t91_fanout_validation_before_network() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    let snap = RatatuiWorkspaceSnapshot::new("ws", "ckpt", "ratatui:ws:k");
    // Empty matrix (validated before any forking).
    let e = h
        .fanout_matrix_cow("ws", &snap, &[])
        .await
        .expect_err("empty matrix");
    assert!(matches!(e, Error::Invalid(_)), "was: {e:?}");
    // Workspace mismatch (checked even when the snapshot fails validation).
    let e = h
        .fanout_matrix_cow(
            "ws",
            &RatatuiWorkspaceSnapshot::new("other", " ", "k"),
            &[TuiSnapshotSpec::new("sc", "demo", "/o")],
        )
        .await
        .expect_err("workspace mismatch");
    assert!(matches!(e, Error::Invalid(_)), "was: {e:?}");
    Ok(())
}

#[tokio::test]
async fn t92_sync_read_empty_path_invalid() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    let e = h.sync_scenario_file("ws", " ", "x").await.expect_err("blank guest path");
    assert!(matches!(e, Error::Invalid(_)));
    let e = h.sync_scenario_file(" ", "/p", "x").await.expect_err("blank workspace id");
    assert!(matches!(e, Error::Invalid(_)));
    let e = h.sync_scenario_file("ws", "/p", " ").await.expect_err("blank contents");
    assert!(matches!(e, Error::Invalid(_)));
    let e = h.read_snapshot_file("ws", " ").await.expect_err("blank guest path");
    assert!(matches!(e, Error::Invalid(_)));
    Ok(())
}

#[tokio::test]
async fn t93_destroy_workspace_unknown_no_error() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    // Idempotent: unknown workspace destroys nothing and does not error.
    h.destroy_workspace("never-existed").await
}

#[tokio::test]
async fn t94_destroy_all_then_counts_zero() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    h.destroy_all().await?;
    assert_eq!(h.tracked_workspace_count().await, 0);
    assert_eq!(h.tracked_snapshot_count().await, 0);
    Ok(())
}

#[tokio::test]
async fn t95_freeze_unknown_workspace_errors() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    let e = h.freeze_workspace("ghost").await.expect_err("unknown workspace");
    assert!(matches!(e, Error::State(_)));
    Ok(())
}

#[test]
fn t96_harness_arc_construction() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::arc(ChronoVmEngine::from_api_key("key")?);
    assert_eq!(Arc::strong_count(&h), 1);
    Ok(())
}

#[test]
fn t97_engine_exec_response_types_debug() {
    let outcome = ExecOutcome {
        stdout: "x".into(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(format!("{outcome:?}").contains("ExecOutcome"));
}

#[test]
fn t98_exec_request_payload_serializes() {
    let payload = ratatui_chronovm_harness::ExecRequestPayload {
        command: "run".into(),
    };
    let v = serde_json::to_value(&payload).unwrap_or_default();
    assert_eq!(v["command"], "run");
}

#[test]
fn t99_tui_matrix_report_serde_roundtrip() {
    let report = TuiMatrixReport {
        checkpoint_id: "ckpt".into(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    let encoded = serde_json::to_string(&report).unwrap_or_default();
    let decoded: TuiMatrixReport =
        serde_json::from_str(&encoded).unwrap_or(TuiMatrixReport { checkpoint_id: String::new(), outcomes: vec![], passed: 0, failed: 0 });
    assert_eq!(report, decoded);
}

#[test]
fn t100_scenario_spec_serde_roundtrip() {
    let s = TuiSnapshotSpec::new("sc", "demo", "/o")
        .with_size(90, 28)
        .with_color_profile(TerminalColorProfile::Ansi256)
        .with_keystrokes(vec!["q".into()])
        .with_timeout(30);
    let encoded = serde_json::to_string(&s).unwrap_or_default();
    let decoded: TuiSnapshotSpec =
        serde_json::from_str(&encoded).unwrap_or(TuiSnapshotSpec::new("", "", ""));
    assert_eq!(s, decoded);
}

#[tokio::test]
async fn t101_harness_engine_shares_template_config() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    assert_eq!(h.engine().config().template, DEFAULT_TEMPLATE);
    assert_eq!(h.engine().config().vcpus, DEFAULT_VCPUS);
    Ok(())
}

#[tokio::test]
async fn t102_track_snapshot_and_retrieve() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    let snap = RatatuiWorkspaceSnapshot::new("ws", "ckpt", "ratatui:ws:k");
    h.track_snapshot(&snap).await;
    assert_eq!(h.tracked_snapshot_count().await, 1);
    let got = h.get_snapshot("ratatui:ws:k").await;
    assert_eq!(got, Some(snap));
    assert!(h.get_snapshot("missing").await.is_none());
    Ok(())
}

#[tokio::test]
async fn t103_wake_unknown_workspace_errors() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    let e = h.wake_workspace("ghost").await.expect_err("unknown workspace");
    assert!(matches!(e, Error::State(_)));
    Ok(())
}

#[tokio::test]
async fn t104_destroy_all_on_empty_harness() -> Result<(), Error> {
    let h = ChronoVmRatatuiHarness::from_api_key("key")?;
    h.destroy_all().await?;
    h.destroy_all().await?; // idempotent second pass
    Ok(())
}

#[test]
fn t105_exec_outcome_success_matrix() {
    let o = ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(o.is_success());
    for code in [1, 2, 124, 137, -1] {
        let o = ExecOutcome {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: code,
        };
        assert!(!o.is_success());
    }
}