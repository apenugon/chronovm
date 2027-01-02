//! Comprehensive unit tests for the Tauri ChronoVM builder crate.

use tauri_chronovm_builder::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_tauri_command, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, ChronoVmEngine, ChronoVmTauriBuilder, CreateSandboxRequest, Error, ErrorKind,
    ExecOutcome, ExecResponse, TauriBuildOutcome, TauriBuildSpec, TauriBundleTarget,
    TauriEnvReason, TauriKvmBuilder, TauriMatrixReport, TauriWorkspace, TauriWorkspaceSnapshot,
    TauriWorkspaceSpec, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TAURI_WORKDIR, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__TAURI_CVM_EXIT__:");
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
fn t07_default_tauri_workdir() {
    assert_eq!(DEFAULT_TAURI_WORKDIR, "/workspace");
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
fn t13_shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn t14_shell_quote_dollar_and_backtick() {
    assert_eq!(shell_quote("$HOME `x`"), "'$HOME `x`'");
}

#[test]
fn t15_shell_quote_newline() {
    assert_eq!(shell_quote("a\nb"), "'a\nb'");
}

// ---------------------------------------------------------------------------
// env / cwd command building
// ---------------------------------------------------------------------------

#[test]
fn t20_build_env_export_simple() {
    assert_eq!(build_env_export("CI", "true"), "export 'CI'='true'");
}

#[test]
fn t21_build_env_export_quoted_value() {
    assert_eq!(
        build_env_export("MSG", "it's ok"),
        r"export 'MSG'='it'\''s ok'"
    );
}

#[test]
fn t22_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("true", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && true");
}

#[test]
fn t23_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("true", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && true");
}

#[test]
fn t24_env_and_cwd_command_both() {
    let cmd = build_env_and_cwd_command("cargo tauri", Some("/app"), &[("CI", "1")]);
    assert_eq!(cmd, "cd '/app' && export 'CI'='1' && cargo tauri");
}

#[test]
fn t25_env_and_cwd_command_empty_cwd_ignored() {
    let cmd = build_env_and_cwd_command("true", Some("   "), &[]);
    assert_eq!(cmd, "true");
}

#[test]
fn t26_env_and_cwd_command_multiple_envs() {
    let cmd = build_env_and_cwd_command("build", None, &[("A", "1"), ("B", "2")]);
    assert_eq!(cmd, "export 'A'='1' && export 'B'='2' && build");
}

#[test]
fn t27_command_with_timeout_no_timeout() {
    assert_eq!(build_command_with_timeout("true", None, None), "true");
}

#[test]
fn t28_command_with_timeout_with_cwd_and_timeout() {
    let cmd = build_command_with_timeout("true", Some("/w"), Some(30));
    let expected = format!("timeout 30 sh -c {}", shell_quote("cd '/w' && true"));
    assert_eq!(cmd, expected);
}

#[test]
fn t29_command_with_timeout_zero_ignored() {
    let cmd = build_command_with_timeout("true", None, Some(0));
    assert_eq!(cmd, "true");
}

// ---------------------------------------------------------------------------
// sentinel wrapping and extraction
// ---------------------------------------------------------------------------

#[test]
fn t30_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("echo hi"));
    assert!(wrapped.contains("__rc=$?"));
}

#[test]
fn t31_extract_exit_code_strips_sentinel() {
    let raw = format!("output line\n{EXIT_SENTINEL_PREFIX}0\n");
    let (clean, code) = extract_exit_code(&raw);
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
}

#[test]
fn t32_extract_exit_code_nonzero() {
    let (clean, code) = extract_exit_code(&format!("{EXIT_SENTINEL_PREFIX}42\n"));
    assert_eq!(code, 42);
    assert_eq!(clean, "");
}

#[test]
fn t33_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("just output\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "just output\n");
}

#[test]
fn t34_extract_exit_code_cmd_done_fallback() {
    let (clean, code) = extract_exit_code(&format!("{CMD_DONE_PREFIX}7\n"));
    assert_eq!(code, 7);
    assert_eq!(clean, "");
}

#[test]
fn t35_extract_exit_code_tauri_sentinel_wins_over_done() {
    let raw = format!("{EXIT_SENTINEL_PREFIX}3\n{CMD_DONE_PREFIX}9\n");
    let (_, code) = extract_exit_code(&raw);
    assert_eq!(code, 3);
}

#[test]
fn t36_extract_exit_code_bad_sentinel_payload_ignored() {
    let (clean, code) = extract_exit_code(&format!("{EXIT_SENTINEL_PREFIX}notanum\n"));
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

#[test]
fn t37_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// base64 helpers
// ---------------------------------------------------------------------------

#[test]
fn t40_base64_roundtrip() {
    let bytes = b"hello tauri \x00\xff";
    let encoded = encode_base64(bytes);
    let decoded = decode_base64_lenient(&encoded);
    assert_eq!(decoded.as_deref(), Some(&bytes[..]));
}

#[test]
fn t41_base64_lenient_strips_whitespace() {
    let encoded = encode_base64(b"abc");
    let with_ws = format!("  {encoded}\n\t ");
    assert_eq!(decode_base64_lenient(&with_ws).as_deref(), Some(&b"abc"[..]));
}

#[test]
fn t42_base64_empty_payload_is_empty_vec() {
    assert_eq!(decode_base64_lenient("   "), Some(Vec::new()));
}

#[test]
fn t43_base64_invalid_returns_none() {
    assert!(decode_base64_lenient("!!!!not-base64!!!!").is_none());
}

#[test]
fn t44_encode_base64_is_single_line() {
    let encoded = encode_base64(&[0u8; 300]);
    assert!(!encoded.contains('\n'));
}

// ---------------------------------------------------------------------------
// file scripts
// ---------------------------------------------------------------------------

#[test]
fn t50_write_file_script_shape() {
    let script = build_write_file_script("/tmp/f.txt", "aGk=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
    assert!(script.contains("aGk="));
    assert!(script.contains("/tmp/f.txt"));
}

#[test]
fn t51_read_file_script_shape() {
    assert_eq!(build_read_file_script("/x"), "base64 '/x'");
}

#[test]
fn t52_mkdir_script_shape() {
    assert_eq!(build_mkdir_script("/w"), "mkdir -p '/w'");
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t60_checkpoint_id_from_daemon() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "ckpt_1"}});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt_1"));
}

#[test]
fn t61_checkpoint_id_from_top_level() {
    let v = serde_json::json!({"checkpoint_id": "ckpt_2"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt_2"));
}

#[test]
fn t62_checkpoint_id_prefers_daemon() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "d"}, "id": "t"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("d"));
}

#[test]
fn t63_checkpoint_id_missing_returns_none() {
    let v = serde_json::json!({"foo": 1});
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t64_checkpoint_id_skips_empty_strings() {
    let v = serde_json::json!({"ckpt_id": "", "id": "real"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("real"));
}

// ---------------------------------------------------------------------------
// error mapping
// ---------------------------------------------------------------------------

#[test]
fn t70_map_status_401_is_denied() {
    let e = map_status_error(reqwest::StatusCode::from_u16(401).unwrap_or_else(|_| unreachable!()), "nope", "exec");
    assert!(matches!(e, Error::Denied(_)));
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn t71_map_status_404_is_unavailable() {
    let e = map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "destroy");
    assert!(matches!(e, Error::Unavailable(_)));
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t72_map_status_409_is_invalid() {
    let e = map_status_error(reqwest::StatusCode::CONFLICT, "dup", "create");
    assert!(matches!(e, Error::Invalid(_)));
}

#[test]
fn t73_map_status_429_is_unavailable() {
    let e = map_status_error(
        reqwest::StatusCode::from_u16(429).unwrap_or_else(|_| unreachable!()),
        "slow",
        "exec",
    );
    assert!(matches!(e, Error::Unavailable(_)));
}

#[test]
fn t74_map_status_500_is_http() {
    let e = map_status_error(
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "boom",
        "exec",
    );
    assert!(matches!(e, Error::Http { .. }));
    assert_eq!(e.kind(), ErrorKind::Failed);
}

#[test]
fn t75_error_kind_classifications() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::State("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
}

#[test]
fn t76_error_display_messages() {
    let e = Error::Invalid("bad spec".into());
    assert!(format!("{e}").contains("bad spec"));
    let e = Error::Timeout("slow build".into());
    assert!(format!("{e}").contains("slow build"));
}

#[test]
fn t77_error_kind_display() {
    assert_eq!(format!("{}", ErrorKind::CleanupUnconfirmed), "cleanup_unconfirmed");
    assert_eq!(format!("{}", ErrorKind::Failed), "failed");
}

// ---------------------------------------------------------------------------
// bundle target enum
// ---------------------------------------------------------------------------

#[test]
fn t80_bundle_target_strings() {
    assert_eq!(TauriBundleTarget::Deb.as_str(), "deb");
    assert_eq!(TauriBundleTarget::Rpm.as_str(), "rpm");
    assert_eq!(TauriBundleTarget::AppImage.as_str(), "appimage");
    assert_eq!(TauriBundleTarget::Nsis.as_str(), "nsis");
    assert_eq!(TauriBundleTarget::All.as_str(), "all");
}

#[test]
fn t81_bundle_target_serde_roundtrip() {
    for target in [
        TauriBundleTarget::Deb,
        TauriBundleTarget::Rpm,
        TauriBundleTarget::AppImage,
        TauriBundleTarget::Nsis,
        TauriBundleTarget::All,
    ] {
        let json = serde_json::to_string(&target).unwrap_or_else(|_| unreachable!());
        let back: TauriBundleTarget =
            serde_json::from_str(&json).unwrap_or_else(|_| unreachable!());
        assert_eq!(back, target);
    }
}

// ---------------------------------------------------------------------------
// env reason enum
// ---------------------------------------------------------------------------

#[test]
fn t82_env_reason_strings() {
    assert_eq!(TauriEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(
        TauriEnvReason::NativeToolchainRequired.as_str(),
        "native_toolchain_required"
    );
    assert_eq!(
        TauriEnvReason::UntrustedPullRequests.as_str(),
        "untrusted_pull_requests"
    );
    assert_eq!(TauriEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(
        TauriEnvReason::ExplicitPolicyOverride.as_str(),
        "explicit_policy_override"
    );
}

// ---------------------------------------------------------------------------
// TauriWorkspaceSpec
// ---------------------------------------------------------------------------

#[test]
fn t90_workspace_spec_defaults() {
    let spec = TauriWorkspaceSpec::new("w1", "/workspace");
    assert_eq!(spec.workspace_id, "w1");
    assert_eq!(spec.workdir, "/workspace");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
}

#[test]
fn t91_workspace_spec_builder_chaining() {
    let spec = TauriWorkspaceSpec::new("w1", "/app")
        .with_template("coding-agent")
        .with_sizing(8, 4096)
        .with_env("CI", "true")
        .with_env("NODE_ENV", "production");
    assert_eq!(spec.template, "coding-agent");
    assert_eq!(spec.vcpus, 8);
    assert_eq!(spec.mem_mib, 4096);
    assert_eq!(spec.env_vars.len(), 2);
}

#[test]
fn t92_workspace_spec_validate_ok() {
    let spec = TauriWorkspaceSpec::new("w1", "/app");
    assert!(spec.validate().is_ok());
}

#[test]
fn t93_workspace_spec_rejects_empty_workspace_id() {
    let spec = TauriWorkspaceSpec::new("  ", "/app");
    assert!(spec.validate().is_err());
}

#[test]
fn t94_workspace_spec_rejects_relative_workdir() {
    let spec = TauriWorkspaceSpec::new("w1", "app");
    assert!(matches!(
        spec.validate(),
        Err(Error::Invalid(m)) if m.contains("absolute")
    ));
}

#[test]
fn t95_workspace_spec_rejects_zero_vcpus() {
    let mut spec = TauriWorkspaceSpec::new("w1", "/app");
    spec.vcpus = 0;
    assert!(spec.validate().is_err());
}

#[test]
fn t96_workspace_spec_rejects_zero_mem() {
    let mut spec = TauriWorkspaceSpec::new("w1", "/app");
    spec.mem_mib = 0;
    assert!(spec.validate().is_err());
}

#[test]
fn t97_workspace_spec_rejects_empty_env_key() {
    let spec = TauriWorkspaceSpec::new("w1", "/app").with_env(" ", "v");
    assert!(spec.validate().is_err());
}

#[test]
fn t98_workspace_config_path_derivation() {
    let spec = TauriWorkspaceSpec::new("w1", "/app/");
    assert_eq!(spec.tauri_config_path(), "/app/tauri.conf.json");
    let spec2 = TauriWorkspaceSpec::new("w2", "/deep/app");
    assert_eq!(spec2.tauri_config_path(), "/deep/app/tauri.conf.json");
}

// ---------------------------------------------------------------------------
// build_tauri_command
// ---------------------------------------------------------------------------

#[test]
fn t100_build_command_minimal() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri");
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(cmd.starts_with("'cargo tauri' build"));
    assert!(cmd.ends_with("--bundles all"));
    assert!(!cmd.contains("--debug"));
}

#[test]
fn t101_build_command_debug_flag() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_debug(true);
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--debug"));
}

#[test]
fn t102_build_command_bundle_target_deb() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_bundle_target(TauriBundleTarget::Deb);
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(cmd.ends_with("--bundles deb"));
}

#[test]
fn t103_build_command_target_triple_quoted() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri")
        .with_target_triple("x86_64-unknown-linux-gnu");
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--target 'x86_64-unknown-linux-gnu'"));
}

#[test]
fn t104_build_command_features_joined_and_quoted() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri")
        .with_feature("custom-protocol")
        .with_feature("tray-icon");
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--features 'custom-protocol,tray-icon'"));
}

#[test]
fn t105_build_command_config_override_quoted() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri")
        .with_config_override(r#"{"version":"9.9.9"}"#);
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--config"));
    assert!(cmd.contains(r#"'{"version":"9.9.9"}'"#));
}

#[test]
fn t106_build_command_rejects_empty_runner() {
    let spec = TauriBuildSpec::new("b1", "   ");
    assert!(matches!(
        build_tauri_command(&spec),
        Err(Error::Invalid(m)) if m.contains("runner")
    ));
}

#[test]
fn t107_build_command_blank_triple_ignored() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_target_triple("  ");
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--target"));
}

#[test]
fn t108_build_command_blank_config_ignored() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_config_override(" ");
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--config"));
}

#[test]
fn t109_build_command_full_matrix() {
    let spec = TauriBuildSpec::new("b1", "/usr/local/bin/cargo tauri")
        .with_bundle_target(TauriBundleTarget::AppImage)
        .with_feature("v2")
        .with_target_triple("aarch64-unknown-linux-gnu")
        .with_config_override("{}");
    let cmd = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--bundles appimage"));
    assert!(cmd.contains("--features 'v2'"));
    assert!(cmd.contains("--target 'aarch64-unknown-linux-gnu'"));
    assert!(cmd.contains("--config '{}'"));
}

#[test]
fn t110_rendered_command_matches_helper() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_debug(true);
    let a = spec.rendered_command().unwrap_or_else(|_| unreachable!());
    let b = build_tauri_command(&spec).unwrap_or_else(|_| unreachable!());
    assert_eq!(a, b);
}

// ---------------------------------------------------------------------------
// TauriBuildSpec validation
// ---------------------------------------------------------------------------

#[test]
fn t120_build_spec_defaults() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri");
    assert_eq!(spec.bundle_target, TauriBundleTarget::All);
    assert!(!spec.debug);
    assert!(spec.features.is_empty());
    assert!(spec.target_triple.is_none());
    assert!(spec.config_override.is_none());
    assert!(spec.cwd.is_none());
    assert!(spec.timeout_secs.is_none());
    assert!(spec.validate().is_ok());
}

#[test]
fn t121_build_spec_rejects_empty_job_id() {
    let spec = TauriBuildSpec::new(" ", "cargo tauri");
    assert!(matches!(
        spec.validate(),
        Err(Error::Invalid(m)) if m.contains("job_id")
    ));
}

#[test]
fn t122_build_spec_rejects_blank_feature() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_feature("  ");
    assert!(matches!(
        spec.validate(),
        Err(Error::Invalid(m)) if m.contains("feature")
    ));
}

#[test]
fn t123_build_spec_rejects_zero_timeout() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_timeout(0);
    assert!(matches!(
        spec.validate(),
        Err(Error::Invalid(m)) if m.contains("timeout")
    ));
}

#[test]
fn t124_build_spec_rejects_blank_triple() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_target_triple("  ");
    assert!(spec.validate().is_err());
}

#[test]
fn t125_build_spec_rejects_blank_config_override() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_config_override("  ");
    assert!(spec.validate().is_err());
}

#[test]
fn t126_build_spec_env_keys_validated() {
    let spec = TauriBuildSpec::new("b1", "cargo tauri").with_env("", "v");
    assert!(matches!(
        spec.validate(),
        Err(Error::Invalid(m)) if m.contains("env")
    ));
}

// ---------------------------------------------------------------------------
// outcomes and reports
// ---------------------------------------------------------------------------

#[test]
fn t130_outcome_success_flag() {
    let mut o = TauriBuildOutcome {
        job_id: "j".into(),
        bundle_target: TauriBundleTarget::Deb,
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        exit_code: 0,
        stdout: "ok".into(),
        stderr: String::new(),
        duration_ms: 5,
    };
    assert!(o.is_success());
    o.exit_code = 1;
    assert!(!o.is_success());
}

#[test]
fn t131_report_retally() {
    fn mk(code: i32) -> TauriBuildOutcome {
        TauriBuildOutcome {
            job_id: "j".into(),
            bundle_target: TauriBundleTarget::All,
            workspace_id: "w".into(),
            sandbox_id: "s".into(),
            exit_code: code,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: 1,
        }
    }
    let mut report = TauriMatrixReport {
        checkpoint_id: "c".into(),
        outcomes: vec![mk(0), mk(0), mk(1)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 1);
    assert!(!report.all_passed());
}

#[test]
fn t132_report_all_passed_requires_nonempty() {
    let report = TauriMatrixReport {
        checkpoint_id: "c".into(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t133_report_all_passed_true_when_clean() {
    let o = TauriBuildOutcome {
        job_id: "j".into(),
        bundle_target: TauriBundleTarget::All,
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    };
    let report = TauriMatrixReport {
        checkpoint_id: "c".into(),
        outcomes: vec![o],
        passed: 1,
        failed: 0,
    };
    assert!(report.all_passed());
}

// ---------------------------------------------------------------------------
// workspace / snapshot types
// ---------------------------------------------------------------------------

#[test]
fn t140_workspace_is_ready_flag() {
    let mut ws = TauriWorkspace {
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        template: DEFAULT_TEMPLATE.into(),
        workdir: "/app".into(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("A".into(), "1".into())],
        tauri_config_path: "/app/tauri.conf.json".into(),
        frozen: false,
    };
    assert!(ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("A", "1")]);
    ws.frozen = true;
    assert!(!ws.is_ready());
}

#[test]
fn t141_snapshot_new_and_validate() {
    let snap = TauriWorkspaceSnapshot::new("w", "ckpt_1", "tauri:w:after-warm");
    assert!(snap.validate().is_ok());
}

#[test]
fn t142_snapshot_rejects_empty_fields() {
    assert!(TauriWorkspaceSnapshot::new("", "c", "k").validate().is_err());
    assert!(TauriWorkspaceSnapshot::new("w", "", "k").validate().is_err());
    assert!(TauriWorkspaceSnapshot::new("w", "c", "").validate().is_err());
}

// ---------------------------------------------------------------------------
// cache key derivation
// ---------------------------------------------------------------------------

#[test]
fn t150_cache_key_deterministic() {
    let k1 = derive_cache_key(&[("Cargo.toml", b"root".as_slice())]);
    let k2 = derive_cache_key(&[("Cargo.toml", b"root".as_slice())]);
    assert_eq!(k1, k2);
    assert!(k1.starts_with("fnv1a:"));
}

#[test]
fn t151_cache_key_sensitive_to_content() {
    let k1 = derive_cache_key(&[("f", b"a".as_slice())]);
    let k2 = derive_cache_key(&[("f", b"b".as_slice())]);
    assert_ne!(k1, k2);
}

#[test]
fn t152_cache_key_sensitive_to_order() {
    let k1 = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let k2 = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(k1, k2);
}

#[test]
fn t153_cache_key_empty_input_is_stable() {
    let k1 = derive_cache_key(&[]);
    let k2 = derive_cache_key(&[]);
    assert_eq!(k1, k2);
}

// ---------------------------------------------------------------------------
// config and client construction
// ---------------------------------------------------------------------------

#[test]
fn t160_config_trims_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com///", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
}

#[test]
fn t161_config_builder_overrides() {
    let cfg = ChronoVmConfig::new("https://x", "k")
        .with_template("coding-agent")
        .with_vcpus(4)
        .with_mem_mib(8192)
        .with_workdir("/w");
    assert_eq!(cfg.template, "coding-agent");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 8192);
    assert_eq!(cfg.workdir, "/w");
}

#[test]
fn t162_config_from_env_missing_key() {
    // Clear nothing: if the env var happens to be set the assertion below is
    // skipped; either path exercises from_env without unwrap.
    let res = ChronoVmConfig::from_env();
    if std::env::var(API_KEY_ENV).is_err() {
        assert!(matches!(res, Err(Error::MissingApiKey)));
    }
}

#[test]
fn t163_client_from_api_key_sets_defaults() {
    let client = ChronoVmClient::from_api_key("cvm_test").unwrap_or_else(|_| unreachable!());
    assert_eq!(client.config().api_key, "cvm_test");
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
}

#[test]
fn t164_client_url_joining() {
    let client = ChronoVmClient::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(
        client.collection_url("/edge/v1/sandboxes"),
        "https://chronovm.com/edge/v1/sandboxes"
    );
    assert_eq!(
        client.sandbox_subpath("sb_1", "/sleep"),
        "https://chronovm.com/edge/v1/sandboxes/sb_1/sleep"
    );
    assert_eq!(
        client.sandbox_subpath("sb_1", "sleep"),
        "https://chronovm.com/edge/v1/sandboxes/sb_1/sleep"
    );
}

#[test]
fn t165_create_request_serialization_shape() {
    let req = CreateSandboxRequest {
        template: "coding-agent".into(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let v = serde_json::to_value(&req).unwrap_or_else(|_| unreachable!());
    assert_eq!(v["template"], "coding-agent");
    assert_eq!(v["vcpus"], 2);
    assert_eq!(v["mem_mib"], 2048);
}

// ---------------------------------------------------------------------------
// exec response normalization
// ---------------------------------------------------------------------------

#[test]
fn t170_exec_outcome_success() {
    let o = ExecOutcome {
        stdout: "ok\n".into(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(o.is_success());
}

#[test]
fn t171_exec_response_daemon_clean_stdout_priority() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"stdout":"top","daemon":{"clean_stdout":"clean","stdout":"d","exit_code":3}}"#,
    )
    .unwrap_or_else(|_| unreachable!());
    assert_eq!(resp.raw_stdout(), "clean");
    assert_eq!(resp.daemon_exit_code(), 3);
}

#[test]
fn t172_exec_response_into_outcome_uses_sentinel() {
    let raw = format!("built fine\n{EXIT_SENTINEL_PREFIX}0\n");
    let resp: ExecResponse = serde_json::from_str(&format!(
        r#"{{"daemon":{{"clean_stdout":{}}}}}"#,
        serde_json::Value::String(raw)
    ))
    .unwrap_or_else(|_| unreachable!());
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "built fine\n");
}

#[test]
fn t173_exec_response_falls_back_to_top_level_fields() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"stdout":"s","stderr":"e","exit_code":0}"#,
    )
    .unwrap_or_else(|_| unreachable!());
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "s\n");
    assert_eq!(out.stderr, "e");
}

#[test]
fn t174_exec_response_missing_fields_default() {
    let resp: ExecResponse = serde_json::from_str("{}").unwrap_or_else(|_| unreachable!());
    assert_eq!(resp.raw_stdout(), "");
    assert_eq!(resp.raw_stderr(), "");
    assert_eq!(resp.daemon_exit_code(), UNKNOWN_EXIT_CODE);
}

// ---------------------------------------------------------------------------
// engine and builder construction (no network)
// ---------------------------------------------------------------------------

#[test]
fn t180_engine_from_api_key() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
}

#[tokio::test]
async fn t181_engine_registry_starts_empty() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    assert!(engine.tracked_sandbox_names().await.is_empty());
}

#[tokio::test]
async fn t182_engine_register_resolve_unregister() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    engine.register_sandbox("w1", "sb_42".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("w1").await, "sb_42");
    // Unknown names resolve to themselves.
    assert_eq!(engine.resolve_sandbox_id("nope").await, "nope");
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    let taken = engine.unregister_take_sandbox("w1").await;
    assert_eq!(taken.as_deref(), Some("sb_42"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn t183_engine_destroy_unknown_is_idempotent() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    // No sandbox registered: destroy_registered must succeed without network.
    engine.destroy_registered_sandbox("ghost").await.unwrap_or_else(|_| unreachable!());
    engine.destroy_all_sandboxes().await.unwrap_or_else(|_| unreachable!());
}

#[tokio::test]
async fn t184_clone_for_parallel_has_independent_registry() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let clone = engine.clone_for_parallel();
    assert_eq!(engine.config().api_key, clone.config().api_key);
    // Clones share config but own separate registries; both start empty.
    assert!(clone.tracked_sandbox_names().await.is_empty());
    assert!(engine.tracked_sandbox_names().await.is_empty());
}

#[tokio::test]
async fn t185_builder_from_api_key() {
    let builder = ChronoVmTauriBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(builder.builder_name(), "chronovm-tauri-builder");
    assert_eq!(builder.tracked_workspace_count().await, 0);
    assert_eq!(builder.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t186_builder_get_unknown_workspace_is_none() {
    let builder = ChronoVmTauriBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(builder.get_workspace("nope").await.is_none());
}

#[tokio::test]
async fn t187_builder_track_and_fetch_snapshot() {
    let builder = ChronoVmTauriBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let snap = TauriWorkspaceSnapshot::new("w", "c", "tauri:w:k");
    builder.track_snapshot(&snap).await;
    assert_eq!(builder.tracked_snapshot_count().await, 1);
    let got = builder.get_snapshot("tauri:w:k").await;
    assert!(got.is_some());
}

#[tokio::test]
async fn t188_trait_object_dispatch() {
    let builder = ChronoVmTauriBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let boxed: Box<dyn TauriKvmBuilder> = Box::new(builder);
    assert_eq!(boxed.builder_name(), "chronovm-tauri-builder");
}

// ---------------------------------------------------------------------------
// serde roundtrips for public data types
// ---------------------------------------------------------------------------

#[test]
fn t190_workspace_spec_serde_roundtrip() {
    let spec = TauriWorkspaceSpec::new("w", "/app").with_env("CI", "1");
    let json = serde_json::to_string(&spec).unwrap_or_else(|_| unreachable!());
    let back: TauriWorkspaceSpec = serde_json::from_str(&json).unwrap_or_else(|_| unreachable!());
    assert_eq!(back, spec);
}

#[test]
fn t191_build_spec_serde_roundtrip() {
    let spec = TauriBuildSpec::new("b", "cargo tauri")
        .with_bundle_target(TauriBundleTarget::Nsis)
        .with_debug(true)
        .with_feature("f");
    let json = serde_json::to_string(&spec).unwrap_or_else(|_| unreachable!());
    let back: TauriBuildSpec = serde_json::from_str(&json).unwrap_or_else(|_| unreachable!());
    assert_eq!(back, spec);
}

#[test]
fn t192_outcome_serde_roundtrip() {
    let o = TauriBuildOutcome {
        job_id: "j".into(),
        bundle_target: TauriBundleTarget::Rpm,
        workspace_id: "w".into(),
        sandbox_id: "s".into(),
        exit_code: 0,
        stdout: "ok".into(),
        stderr: String::new(),
        duration_ms: 42,
    };
    let json = serde_json::to_string(&o).unwrap_or_else(|_| unreachable!());
    let back: TauriBuildOutcome = serde_json::from_str(&json).unwrap_or_else(|_| unreachable!());
    assert_eq!(back, o);
}