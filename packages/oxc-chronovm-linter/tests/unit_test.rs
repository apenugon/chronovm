//! Comprehensive unit tests for the oxc linter ChronoVM runner crate.

use oxc_chronovm_linter::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_oxlint_command,
    build_mkdir_script, build_read_file_script, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, Error, ErrorKind,
    OxlintEnvReason, OxlintFanoutReport, OxlintSweepOutcome,
    OxlintSweepSpec, OxlintWorkspace, OxlintWorkspaceSnapshot, OxlintWorkspaceSpec, OxlintSeverity,
    API_KEY_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__OXLINT_CVM_EXIT__:");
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
    assert_eq!(oxc_chronovm_linter::BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(oxc_chronovm_linter::WORKDIR_ENV, "CHRONOVM_WORKDIR");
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
    let cmd = build_env_and_cwd_command("oxlint src/", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && oxlint src/");
}

#[test]
fn t15_build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("oxlint test/", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && oxlint test/");
}

#[test]
fn t16_build_env_and_cwd_command_both() {
    let cmd = build_env_and_cwd_command(
        "oxlint lint/",
        Some("/src"),
        &[("A", "1"), ("B", "2")],
    );
    assert_eq!(
        cmd,
        "cd '/src' && export 'A'='1' && export 'B'='2' && oxlint lint/"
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
// oxlint CLI rendering
// ---------------------------------------------------------------------------

#[test]
fn t19_build_oxlint_command_basic() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()]);
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.starts_with("oxlint"));
    assert!(cmd.contains("'src/'"));
}

#[test]
fn t20_build_oxlint_command_with_severity_deny() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()])
        .with_rules([(OxlintSeverity::Deny, "no-unused-vars".to_string())]);
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.contains("-D"));
    assert!(cmd.contains("'no-unused-vars'"));
}

#[test]
fn t21_build_oxlint_command_with_severity_warn() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()])
        .with_rules([(OxlintSeverity::Warn, "eqeqeq".to_string())]);
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.contains("-W"));
    assert!(cmd.contains("'eqeqeq'"));
}

#[test]
fn t22_build_oxlint_command_with_severity_allow() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()])
        .with_rules([(OxlintSeverity::Allow, "console-log".to_string())]);
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.contains("-A"));
    assert!(cmd.contains("'console-log'"));
}

#[test]
fn t23_build_oxlint_command_fix_flag() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()]).with_fix(true);
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.contains("--fix"));
}

#[test]
fn t24_build_oxlint_command_json_flag() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()]).with_json(true);
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.contains("--format=json"));
}

#[test]
fn t25_build_oxlint_command_config_path() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()])
        .with_config("/custom/.oxlintrc.json");
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.contains("--config"));
    assert!(cmd.contains("'/custom/.oxlintrc.json'"));
}

#[test]
fn t26_build_oxlint_command_threads() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()]).with_threads(8);
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.contains("--threads"));
    assert!(cmd.contains("8"));
}

#[test]
fn t27_build_oxlint_command_empty_paths_errors() {
    let sweep = OxlintSweepSpec::new("lint-1", vec![]);
    let err = build_oxlint_command(&sweep).expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t28_build_oxlint_command_multiple_paths() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string(), "lib/".to_string()]);
    let cmd = build_oxlint_command(&sweep).expect("cmd");
    assert!(cmd.contains("'src/'"));
    assert!(cmd.contains("'lib/'"));
}

// ---------------------------------------------------------------------------
// command wrappers
// ---------------------------------------------------------------------------

#[test]
fn t29_build_wrapped_command() {
    let cmd = build_wrapped_command("echo test");
    assert!(cmd.contains("echo test"));
    assert!(cmd.contains("__OXLINT_CVM_EXIT__"));
}

#[test]
fn t30_build_command_with_timeout_no_timeout() {
    let cmd = build_command_with_timeout("echo test", None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn t31_build_command_with_timeout_with_cwd() {
    let cmd = build_command_with_timeout("echo test", Some("/workspace"), None);
    assert!(cmd.contains("cd '/workspace' &&"));
    assert!(cmd.contains("echo test"));
}

#[test]
fn t32_build_command_with_timeout_with_timeout() {
    let cmd = build_command_with_timeout("echo test", None, Some(60));
    assert!(cmd.contains("timeout 60"));
    assert!(cmd.contains("echo test"));
}

#[test]
fn t33_build_command_with_timeout_both() {
    let cmd = build_command_with_timeout("echo test", Some("/src"), Some(30));
    // When both cwd and timeout are present, the command is wrapped:
    // timeout 30 sh -c 'cd '\''/src'\'' && echo test'
    assert!(cmd.contains("timeout 30"));
    assert!(cmd.contains("/src"));
    assert!(cmd.contains("echo test"));
}

// ---------------------------------------------------------------------------
// file I/O scripts
// ---------------------------------------------------------------------------

#[test]
fn t34_build_write_file_script() {
    let script = build_write_file_script("/workspace/file.txt", "aGVsbG8=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("/workspace/file.txt"));
    assert!(script.contains("base64 -d"));
}

#[test]
fn t35_build_read_file_script() {
    let script = build_read_file_script("/workspace/file.txt");
    assert!(script.contains("base64"));
    assert!(script.contains("/workspace/file.txt"));
}

#[test]
fn t36_build_mkdir_script() {
    let script = build_mkdir_script("/workspace/test");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("/workspace/test"));
}

// ---------------------------------------------------------------------------
// base64 encoding/decoding
// ---------------------------------------------------------------------------

#[test]
fn t37_encode_base64_simple() {
    let encoded = encode_base64(b"hello");
    assert_eq!(encoded, "aGVsbG8=");
}

#[test]
fn t38_decode_base64_lenient_valid() {
    let decoded = decode_base64_lenient("aGVsbG8=");
    assert_eq!(decoded, Some(b"hello".to_vec()));
}

#[test]
fn t39_decode_base64_lenient_whitespace() {
    let decoded = decode_base64_lenient("aGVs\nbG8=");
    assert_eq!(decoded, Some(b"hello".to_vec()));
}

#[test]
fn t40_decode_base64_lenient_empty() {
    let decoded = decode_base64_lenient("");
    assert_eq!(decoded, Some(Vec::new()));
}

#[test]
fn t41_decode_base64_lenient_invalid() {
    let decoded = decode_base64_lenient("not!valid!base64!");
    assert_eq!(decoded, None);
}

// ---------------------------------------------------------------------------
// exit code extraction
// ---------------------------------------------------------------------------

#[test]
fn t42_extract_exit_code_with_sentinel() {
    let (clean, code) = extract_exit_code("output here\n__OXLINT_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean.trim(), "output here");
}

#[test]
fn t43_extract_exit_code_with_cmd_done() {
    let (clean, code) = extract_exit_code("stdout\n__CMD_DONE__:1\n");
    assert_eq!(code, 1);
    assert_eq!(clean.trim(), "stdout");
}

#[test]
fn t44_extract_exit_code_no_sentinel() {
    let (clean, code) = extract_exit_code("just output\n");
    assert_eq!(code, 0);
    assert_eq!(clean.trim(), "just output");
}

#[test]
fn t45_extract_exit_code_sentinel_priority() {
    // OXLINT sentinel takes priority over CMD_DONE
    let (clean, code) = extract_exit_code("__OXLINT_CVM_EXIT__:99\n__CMD_DONE__:1\n");
    assert_eq!(code, 99);
    assert!(clean.trim().is_empty());
}

// ---------------------------------------------------------------------------
// timeout detection
// ---------------------------------------------------------------------------

#[test]
fn t46_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
    assert!(!is_timeout_exit(123));
}

// ---------------------------------------------------------------------------
// error mapping
// ---------------------------------------------------------------------------

#[test]
fn t47_map_status_error_401() {
    let err = map_status_error(reqwest::StatusCode::UNAUTHORIZED, "denied", "test");
    assert_eq!(err.kind(), ErrorKind::Denied);
}

#[test]
fn t48_map_status_error_404() {
    let err = map_status_error(reqwest::StatusCode::NOT_FOUND, "not found", "test");
    assert_eq!(err.kind(), ErrorKind::Unavailable);
}

#[test]
fn t49_map_status_error_429() {
    let err = map_status_error(
        reqwest::StatusCode::from_u16(429).expect("status"),
        "rate limited",
        "test",
    );
    assert_eq!(err.kind(), ErrorKind::Unavailable);
}

#[test]
fn t50_map_status_error_500() {
    let err = map_status_error(reqwest::StatusCode::INTERNAL_SERVER_ERROR, "oops", "test");
    assert_eq!(err.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t51_extract_checkpoint_id_from_daemon() {
    let json = serde_json::json!({"daemon": {"ckpt_id": "ckpt_123"}});
    let id = extract_checkpoint_id(&json);
    assert_eq!(id, Some("ckpt_123".to_string()));
}

#[test]
fn t52_extract_checkpoint_id_fallback() {
    let json = serde_json::json!({"checkpoint_id": "ckpt_456"});
    let id = extract_checkpoint_id(&json);
    assert_eq!(id, Some("ckpt_456".to_string()));
}

#[test]
fn t53_extract_checkpoint_id_missing() {
    let json = serde_json::json!({});
    let id = extract_checkpoint_id(&json);
    assert_eq!(id, None);
}

// ---------------------------------------------------------------------------
// workspace spec validation
// ---------------------------------------------------------------------------

#[test]
fn t54_workspace_spec_validation_valid() {
    let spec = OxlintWorkspaceSpec::new("env-1", "/workspace");
    assert!(spec.validate().is_ok());
}

#[test]
fn t55_workspace_spec_validation_empty_id() {
    let spec = OxlintWorkspaceSpec::new("", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t56_workspace_spec_validation_relative_path() {
    let spec = OxlintWorkspaceSpec::new("env-1", "relative");
    assert!(spec.validate().is_err());
}

#[test]
fn t57_workspace_spec_validation_zero_vcpus() {
    let spec = OxlintWorkspaceSpec::new("env-1", "/workspace").with_sizing(0, 2048);
    assert!(spec.validate().is_err());
}

// ---------------------------------------------------------------------------
// sweep spec validation
// ---------------------------------------------------------------------------

#[test]
fn t58_sweep_spec_validation_valid() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()]);
    assert!(sweep.validate().is_ok());
}

#[test]
fn t59_sweep_spec_validation_empty_id() {
    let sweep = OxlintSweepSpec::new("", vec!["src/".to_string()]);
    assert!(sweep.validate().is_err());
}

#[test]
fn t60_sweep_spec_validation_empty_paths() {
    let sweep = OxlintSweepSpec::new("lint-1", vec![]);
    assert!(sweep.validate().is_err());
}

// ---------------------------------------------------------------------------
// cache key derivation
// ---------------------------------------------------------------------------

#[test]
fn t61_derive_cache_key_deterministic() {
    let k1 = derive_cache_key(&[("file.txt", b"hello")]);
    let k2 = derive_cache_key(&[("file.txt", b"hello")]);
    assert_eq!(k1, k2);
}

#[test]
fn t62_derive_cache_key_different_inputs() {
    let k1 = derive_cache_key(&[("file.txt", b"hello")]);
    let k2 = derive_cache_key(&[("file.txt", b"world")]);
    assert_ne!(k1, k2);
}

#[test]
fn t63_derive_cache_key_multiple_files() {
    let k1 = derive_cache_key(&[("a.txt", b"1"), ("b.txt", b"2")]);
    let k2 = derive_cache_key(&[("a.txt", b"1"), ("b.txt", b"3")]);
    assert_ne!(k1, k2);
}

// ---------------------------------------------------------------------------
// config builder
// ---------------------------------------------------------------------------

#[test]
fn t64_chrono_config_builder() {
    let cfg = ChronoVmConfig::new("https://api.example.com", "key123")
        .with_template("custom-template")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workdir("/custom");
    assert_eq!(cfg.base_url, "https://api.example.com");
    assert_eq!(cfg.api_key, "key123");
    assert_eq!(cfg.template, "custom-template");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/custom");
}

#[test]
fn t65_chrono_config_trim_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://api.example.com/", "key");
    assert_eq!(cfg.base_url, "https://api.example.com");
}

// ---------------------------------------------------------------------------
// env reason variants
// ---------------------------------------------------------------------------

#[test]
fn t66_oxlint_env_reason_strings() {
    assert_eq!(
        OxlintEnvReason::ParallelCoWFanout.as_str(),
        "parallel_cow_fanout"
    );
    assert_eq!(
        OxlintEnvReason::NativeToolchainRequired.as_str(),
        "native_toolchain_required"
    );
    assert_eq!(
        OxlintEnvReason::UntrustedSourceFiles.as_str(),
        "untrusted_source_files"
    );
    assert_eq!(OxlintEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(
        OxlintEnvReason::ExplicitPolicyOverride.as_str(),
        "explicit_policy_override"
    );
}

// ---------------------------------------------------------------------------
// outcome success checks
// ---------------------------------------------------------------------------

#[test]
fn t67_sweep_outcome_is_success() {
    let outcome = OxlintSweepOutcome {
        sweep_id: "lint-1".to_string(),
        workspace_id: "env-1".to_string(),
        sandbox_id: "sandbox-1".to_string(),
        exit_code: 0,
        stdout: "".to_string(),
        stderr: "".to_string(),
        duration_ms: 100,
    };
    assert!(outcome.is_success());
}

#[test]
fn t68_sweep_outcome_is_not_success() {
    let outcome = OxlintSweepOutcome {
        sweep_id: "lint-1".to_string(),
        workspace_id: "env-1".to_string(),
        sandbox_id: "sandbox-1".to_string(),
        exit_code: 1,
        stdout: "".to_string(),
        stderr: "".to_string(),
        duration_ms: 100,
    };
    assert!(!outcome.is_success());
}

// ---------------------------------------------------------------------------
// fanout report logic
// ---------------------------------------------------------------------------

#[test]
fn t69_fanout_report_all_passed() {
    let mut report = OxlintFanoutReport {
        checkpoint_id: "ckpt_123".to_string(),
        outcomes: vec![
            OxlintSweepOutcome {
                sweep_id: "lint-1".to_string(),
                workspace_id: "env-1".to_string(),
                sandbox_id: "sb-1".to_string(),
                exit_code: 0,
                stdout: "".to_string(),
                stderr: "".to_string(),
                duration_ms: 100,
            },
            OxlintSweepOutcome {
                sweep_id: "lint-2".to_string(),
                workspace_id: "env-1".to_string(),
                sandbox_id: "sb-2".to_string(),
                exit_code: 0,
                stdout: "".to_string(),
                stderr: "".to_string(),
                duration_ms: 100,
            },
        ],
        passed: 2,
        failed: 0,
    };
    assert!(report.all_passed());
    report.retally();
    assert_eq!(report.passed, 2);
}

#[test]
fn t70_fanout_report_partial_failures() {
    let mut report = OxlintFanoutReport {
        checkpoint_id: "ckpt_123".to_string(),
        outcomes: vec![
            OxlintSweepOutcome {
                sweep_id: "lint-1".to_string(),
                workspace_id: "env-1".to_string(),
                sandbox_id: "sb-1".to_string(),
                exit_code: 0,
                stdout: "".to_string(),
                stderr: "".to_string(),
                duration_ms: 100,
            },
            OxlintSweepOutcome {
                sweep_id: "lint-2".to_string(),
                workspace_id: "env-1".to_string(),
                sandbox_id: "sb-2".to_string(),
                exit_code: 1,
                stdout: "".to_string(),
                stderr: "".to_string(),
                duration_ms: 100,
            },
        ],
        passed: 1,
        failed: 1,
    };
    assert!(!report.all_passed());
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 1);
}

// ---------------------------------------------------------------------------
// workspace snapshot validation
// ---------------------------------------------------------------------------

#[test]
fn t71_snapshot_validation_valid() {
    let snap = OxlintWorkspaceSnapshot::new("env-1", "ckpt_123", "key");
    assert!(snap.validate().is_ok());
}

#[test]
fn t72_snapshot_validation_empty_workspace_id() {
    let snap = OxlintWorkspaceSnapshot::new("", "ckpt_123", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t73_snapshot_validation_empty_checkpoint() {
    let snap = OxlintWorkspaceSnapshot::new("env-1", "", "key");
    assert!(snap.validate().is_err());
}

// ---------------------------------------------------------------------------
// workspace helpers
// ---------------------------------------------------------------------------

#[test]
fn t74_workspace_is_ready() {
    let ws = OxlintWorkspace {
        workspace_id: "env-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        template: "coding-agent".to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        oxlintrc_path: "/workspace/.oxlintrc.json".to_string(),
        frozen: false,
    };
    assert!(ws.is_ready());
}

#[test]
fn t75_workspace_not_ready_when_frozen() {
    let ws = OxlintWorkspace {
        workspace_id: "env-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        template: "coding-agent".to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        oxlintrc_path: "/workspace/.oxlintrc.json".to_string(),
        frozen: true,
    };
    assert!(!ws.is_ready());
}

// ---------------------------------------------------------------------------
// error kind classification
// ---------------------------------------------------------------------------

#[test]
fn t76_error_kind_classification() {
    let err = Error::Invalid("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Invalid);

    let err = Error::Process("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Failed);

    let err = Error::Timeout("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Timeout);
}

// ---------------------------------------------------------------------------
// sweep builder methods
// ---------------------------------------------------------------------------

#[test]
fn t77_sweep_spec_builder_fluent() {
    let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()])
        .with_rules([(OxlintSeverity::Deny, "rule-1".to_string())])
        .with_fix(true)
        .with_json(true)
        .with_config("/path/config.json")
        .with_threads(4)
        .with_cwd("/custom")
        .with_env("CI", "true")
        .with_timeout(300);

    assert_eq!(sweep.rules.len(), 1);
    assert!(sweep.fix);
    assert!(sweep.format_json);
    assert!(sweep.config_path.is_some());
    assert_eq!(sweep.threads, Some(4));
    assert!(sweep.cwd.is_some());
    assert!(!sweep.env.is_empty());
    assert_eq!(sweep.timeout_secs, Some(300));
}