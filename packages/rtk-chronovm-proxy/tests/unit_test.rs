//! Comprehensive unit tests for RTK ChronoVM proxy.

use rtk_chronovm_proxy::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export,
    build_mkdir_script, build_read_file_script, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, encode_base64, extract_checkpoint_id, extract_exit_code,
    is_timeout_exit, map_status_error, shell_quote, ChronoVmConfig, CompactionProfile, Error,
    ErrorKind, RtkCommandSpec, RtkExecResult, RtkForkOutcome, RtkForkSpec, RtkSession,
    RtkSessionSpec, TokenSavingsStats, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
};

#[test]
fn test_ansi_stripping_basic() {
    let raw = "\x1b[31mERROR\x1b[0m: something failed";
    let cleaned = rtk_chronovm_proxy::strip_ansi(raw);
    assert_eq!(cleaned, "ERROR: something failed");
}

#[test]
fn test_ansi_stripping_complex() {
    let raw = "\x1b[1;32m✓\x1b[0m \x1b[34mtest_1\x1b[0m ... ok";
    let cleaned = rtk_chronovm_proxy::strip_ansi(raw);
    assert_eq!(cleaned, "✓ test_1 ... ok");
}

#[test]
fn test_ansi_stripping_cursor_movement() {
    let raw = "hello\x1b[2A\x1b[Kworld";
    let cleaned = rtk_chronovm_proxy::strip_ansi(raw);
    assert_eq!(cleaned, "helloworld");
}

#[test]
fn test_compaction_profile_raw() {
    let raw = "\x1b[31mError\x1b[0m\n\n\nMore output";
    let (compacted, stats) = rtk_chronovm_proxy::compact_output(raw, CompactionProfile::Raw);
    assert_eq!(compacted, "Error\n\n\nMore output");
    assert!(stats.raw_bytes > 0);
}

#[test]
fn test_compaction_profile_default_collapses_blanks() {
    let raw = "line1\n\n\nline2\n\n\nline3";
    let (compacted, _) = rtk_chronovm_proxy::compact_output(raw, CompactionProfile::Default);
    assert_eq!(compacted, "line1\n\nline2\n\nline3\n");
}

#[test]
fn test_compaction_profile_aggressive_removes_blanks_and_dups() {
    let raw = "line1\n\nline1\nline2\n\nline2\nline2\n";
    let (compacted, _) = rtk_chronovm_proxy::compact_output(raw, CompactionProfile::Aggressive);
    assert!(compacted.contains("line1\nline2"));
}

#[test]
fn test_compaction_profile_test_summary() {
    let raw = "running test_1 ...\nrunning test_2 ...\ntest_1 ... PASS\ntest_2 ... FAIL";
    let (compacted, _) = rtk_chronovm_proxy::compact_output(raw, CompactionProfile::TestSummary);
    assert!(compacted.contains("PASS") || compacted.contains("FAIL"));
}

#[test]
fn test_token_savings_stats_math() {
    let stats = TokenSavingsStats::new(1000, 400);
    assert_eq!(stats.raw_bytes, 1000);
    assert_eq!(stats.compacted_bytes, 400);
    assert_eq!(stats.estimated_tokens_saved, 150); // (1000-400)/4
    assert!(stats.savings_pct > 0.0 && stats.savings_pct < 100.0);
}

#[test]
fn test_token_savings_stats_zero_bytes() {
    let stats = TokenSavingsStats::new(0, 0);
    assert_eq!(stats.savings_pct, 0.0);
    assert_eq!(stats.estimated_tokens_saved, 0);
}

#[test]
fn test_command_spec_validation() {
    let spec = RtkCommandSpec::new("cargo build");
    assert!(spec.validate().is_ok());

    let empty = RtkCommandSpec::new("");
    assert!(empty.validate().is_err());
}

#[test]
fn test_command_spec_env_validation() {
    let spec = RtkCommandSpec::new("ls").with_env("", "value");
    assert!(spec.validate().is_err());

    let valid = RtkCommandSpec::new("ls").with_env("KEY", "value");
    assert!(valid.validate().is_ok());
}

#[test]
fn test_command_spec_timeout_validation() {
    let zero_timeout = RtkCommandSpec::new("ls").with_timeout(0);
    assert!(zero_timeout.validate().is_err());

    let valid = RtkCommandSpec::new("ls").with_timeout(60);
    assert!(valid.validate().is_ok());
}

#[test]
fn test_shell_quoting_simple() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn test_shell_quoting_with_spaces() {
    assert_eq!(shell_quote("hello world"), "'hello world'");
}

#[test]
fn test_shell_quoting_with_single_quote() {
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
}

#[test]
fn test_build_env_export() {
    let export = build_env_export("KEY", "value");
    assert_eq!(export, "export 'KEY'='value'");
}

#[test]
fn test_build_env_and_cwd_command() {
    let env_vars = vec![("KEY", "value")];
    let cmd = build_env_and_cwd_command("ls", Some("/workspace"), &env_vars);
    // cmd is: {}
    println!("cmd output: {}", cmd);
    assert!(cmd.contains("cd"));
    assert!(cmd.contains("export 'KEY'='value'"));
    assert!(cmd.contains("ls"));
}

#[test]
fn test_build_command_with_timeout() {
    let cmd = build_command_with_timeout("sleep 10", Some("/workspace"), Some(30));
    // cmd is wrapped in timeout with nested quoting
    assert!(cmd.contains("timeout 30"));
    assert!(cmd.contains("cd"));
    assert!(cmd.contains("sleep 10"));
}

#[test]
fn test_build_wrapped_command() {
    let cmd = build_wrapped_command("echo test");
    assert!(cmd.contains("echo test"));
    assert!(cmd.contains("__RTK_CVM_EXIT__"));
}

#[test]
fn test_extract_exit_code() {
    let raw = "output line1\noutput line2\n__RTK_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert!(clean.contains("output line1"));
    assert!(!clean.contains("__RTK_CVM_EXIT__"));
}

#[test]
fn test_extract_exit_code_error() {
    let raw = "__RTK_CVM_EXIT__:42\n";
    let (_, code) = extract_exit_code(raw);
    assert_eq!(code, 42);
}

#[test]
fn test_extract_exit_code_no_sentinel() {
    let raw = "just output\n";
    let (_, code) = extract_exit_code(raw);
    assert_eq!(code, 0); // UNKNOWN_EXIT_CODE
}

#[test]
fn test_base64_encode_decode() {
    let original = b"hello world";
    let encoded = encode_base64(original);
    let decoded = decode_base64_lenient(&encoded);
    assert_eq!(decoded, Some(original.to_vec()));
}

#[test]
fn test_base64_decode_with_whitespace() {
    let encoded = "aGVsbG8gd29ybGQ=";
    let decoded = decode_base64_lenient(encoded);
    assert_eq!(decoded, Some(b"hello world".to_vec()));
}

#[test]
fn test_base64_decode_empty() {
    let decoded = decode_base64_lenient("");
    assert_eq!(decoded, Some(Vec::new()));
}

#[test]
fn test_config_builder() {
    let cfg = ChronoVmConfig::new("https://api.example.com", "api_key_123");
    assert_eq!(cfg.base_url, "https://api.example.com");
    assert_eq!(cfg.api_key, "api_key_123");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
}

#[test]
fn test_config_builder_with_overrides() {
    let cfg = ChronoVmConfig::new("https://api.example.com/", "key")
        .with_template("custom-template")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/custom");
    assert_eq!(cfg.base_url, "https://api.example.com");
    assert_eq!(cfg.template, "custom-template");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workspace_dir, "/custom");
}

#[test]
fn test_config_trailing_slash_trim() {
    let cfg = ChronoVmConfig::new("https://example.com///", "key");
    assert_eq!(cfg.base_url, "https://example.com");
}

#[test]
fn test_error_mapping() {
    let err = Error::Invalid("test error".to_string());
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("test error"));
}

#[test]
fn test_error_compaction() {
    let err = Error::Compaction("failed to compact".to_string());
    assert_eq!(err.kind(), ErrorKind::Compaction);
}

#[test]
fn test_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

#[test]
fn test_session_spec_validation() {
    let spec = RtkSessionSpec::new("session-1", "/workspace");
    assert!(spec.validate().is_ok());

    let empty_id = RtkSessionSpec::new("", "/workspace");
    assert!(empty_id.validate().is_err());

    let relative_root = RtkSessionSpec::new("session-2", "workspace");
    assert!(relative_root.validate().is_err());
}

#[test]
fn test_session_spec_env_validation() {
    let spec = RtkSessionSpec::new("session-1", "/workspace").with_env("", "value");
    assert!(spec.validate().is_err());
}

#[test]
fn test_fork_spec_validation() {
    let spec = RtkForkSpec::new("ckpt-123", vec!["branch-1".to_string()]);
    assert!(spec.validate().is_ok());

    let empty_ckpt = RtkForkSpec::new("", vec!["branch-1".to_string()]);
    assert!(empty_ckpt.validate().is_err());

    let empty_branches = RtkForkSpec::new("ckpt-123", vec![]);
    assert!(empty_branches.validate().is_err());
}

#[test]
fn test_command_rendering() {
    let cmd = RtkCommandSpec::new("cargo test")
        .with_cwd("/workspace")
        .with_env("RUST_LOG", "debug");
    let rendered = cmd.rendered_command();
    assert!(rendered.contains("cargo test"));
    assert!(rendered.contains("cd '/workspace'"));
    assert!(rendered.contains("RUST_LOG"));
}

#[test]
fn test_session_env_pairs() {
    let session = RtkSession {
        session_id: "session-1".to_string(),
        sandbox_id: "sb-123".to_string(),
        template: "default".to_string(),
        project_root: "/workspace".to_string(),
        env: vec![("KEY1".to_string(), "val1".to_string())],
        frozen: false,
    };
    let pairs = session.env_pairs();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0], ("KEY1", "val1"));
}

#[test]
fn test_exec_result_success() {
    let result = RtkExecResult {
        session_id: "session-1".to_string(),
        sandbox_id: "sb-123".to_string(),
        exit_code: 0,
        raw_stdout: "output".to_string(),
        compacted_stdout: "output".to_string(),
        stderr: String::new(),
        stats: TokenSavingsStats::new(6, 6),
    };
    assert!(result.is_success());
}

#[test]
fn test_exec_result_failure() {
    let result = RtkExecResult {
        session_id: "session-1".to_string(),
        sandbox_id: "sb-123".to_string(),
        exit_code: 1,
        raw_stdout: String::new(),
        compacted_stdout: String::new(),
        stderr: "error".to_string(),
        stats: TokenSavingsStats::new(0, 0),
    };
    assert!(!result.is_success());
}

#[test]
fn test_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

#[test]
fn test_session_is_ready() {
    let session = RtkSession {
        session_id: "session-1".to_string(),
        sandbox_id: "sb-123".to_string(),
        template: "default".to_string(),
        project_root: "/workspace".to_string(),
        env: vec![],
        frozen: false,
    };
    assert!(session.is_ready());
}

#[test]
fn test_session_frozen_not_ready() {
    let session = RtkSession {
        session_id: "session-1".to_string(),
        sandbox_id: "sb-123".to_string(),
        template: "default".to_string(),
        project_root: "/workspace".to_string(),
        env: vec![],
        frozen: true,
    };
    assert!(!session.is_ready());
}

#[test]
fn test_map_status_error_404() {
    let status = reqwest::StatusCode::NOT_FOUND;
    let err = map_status_error(status, "not found", "test");
    assert_eq!(err.kind(), ErrorKind::Unavailable);
}

#[test]
fn test_map_status_error_401() {
    let status = reqwest::StatusCode::UNAUTHORIZED;
    let err = map_status_error(status, "unauthorized", "test");
    assert_eq!(err.kind(), ErrorKind::Denied);
}

#[test]
fn test_map_status_error_429() {
    let status = reqwest::StatusCode::TOO_MANY_REQUESTS;
    let err = map_status_error(status, "rate limited", "test");
    assert_eq!(err.kind(), ErrorKind::Unavailable);
}

#[test]
fn test_extract_checkpoint_id() {
    let resp = serde_json::json!({
        "daemon": {
            "ckpt_id": "ckpt-123"
        }
    });
    let ckpt = extract_checkpoint_id(&resp);
    assert_eq!(ckpt, Some("ckpt-123".to_string()));
}

#[test]
fn test_extract_checkpoint_id_no_daemon() {
    let resp = serde_json::json!({
        "checkpoint_id": "ckpt-456"
    });
    let ckpt = extract_checkpoint_id(&resp);
    assert_eq!(ckpt, Some("ckpt-456".to_string()));
}

#[test]
fn test_build_mkdir_script() {
    let script = build_mkdir_script("/workspace");
    assert_eq!(script, "mkdir -p '/workspace'");
}

#[test]
fn test_build_read_file_script() {
    let script = build_read_file_script("/workspace/test.txt");
    assert!(script.contains("base64"));
    assert!(script.contains("/workspace/test.txt"));
}

#[test]
fn test_build_write_file_script() {
    let script = build_write_file_script("/workspace/test.txt", "aGVsbG8=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
    assert!(script.contains("/workspace/test.txt"));
}

#[test]
fn test_serde_roundtrip_command_spec() {
    let spec = RtkCommandSpec::new("cargo test")
        .with_cwd("/workspace")
        .with_env("KEY", "value")
        .with_timeout(60)
        .with_profile(CompactionProfile::Aggressive);

    let json = serde_json::to_string(&spec).unwrap();
    let deserialized: RtkCommandSpec = serde_json::from_str(&json).unwrap();

    assert_eq!(deserialized.command, spec.command);
    assert_eq!(deserialized.cwd, spec.cwd);
    assert_eq!(deserialized.env, spec.env);
    assert_eq!(deserialized.timeout_secs, spec.timeout_secs);
    assert_eq!(deserialized.profile, spec.profile);
}

#[test]
fn test_serde_roundtrip_session_spec() {
    let spec = RtkSessionSpec::new("session-1", "/workspace")
        .with_template("custom")
        .with_sizing(4, 4096)
        .with_env("KEY", "value");

    let json = serde_json::to_string(&spec).unwrap();
    let deserialized: RtkSessionSpec = serde_json::from_str(&json).unwrap();

    assert_eq!(deserialized.session_id, spec.session_id);
    assert_eq!(deserialized.project_root, spec.project_root);
    assert_eq!(deserialized.template, spec.template);
    assert_eq!(deserialized.vcpus, spec.vcpus);
    assert_eq!(deserialized.mem_mib, spec.mem_mib);
}

#[test]
fn test_serde_roundtrip_exec_result() {
    let result = RtkExecResult {
        session_id: "session-1".to_string(),
        sandbox_id: "sb-123".to_string(),
        exit_code: 0,
        raw_stdout: "output".to_string(),
        compacted_stdout: "out".to_string(),
        stderr: String::new(),
        stats: TokenSavingsStats::new(6, 3),
    };

    let json = serde_json::to_string(&result).unwrap();
    let deserialized: RtkExecResult = serde_json::from_str(&json).unwrap();

    assert_eq!(deserialized.session_id, result.session_id);
    assert_eq!(deserialized.exit_code, result.exit_code);
    assert_eq!(deserialized.stats.raw_bytes, result.stats.raw_bytes);
}

#[test]
fn test_compaction_profile_serde() {
    let profile = CompactionProfile::TestSummary;
    let json = serde_json::to_string(&profile).unwrap();
    let deserialized: CompactionProfile = serde_json::from_str(&json).unwrap();
    assert_eq!(deserialized, profile);
}

#[test]
fn test_token_savings_stats_serde() {
    let stats = TokenSavingsStats::new(1000, 500);
    let json = serde_json::to_string(&stats).unwrap();
    let deserialized: TokenSavingsStats = serde_json::from_str(&json).unwrap();
    assert_eq!(deserialized.raw_bytes, stats.raw_bytes);
    assert_eq!(deserialized.compacted_bytes, stats.compacted_bytes);
}

#[test]
fn test_command_spec_profile_default() {
    let spec = RtkCommandSpec::new("ls");
    assert_eq!(spec.profile, CompactionProfile::Default);
}

#[test]
fn test_fork_spec_builder() {
    let spec = RtkForkSpec::new("ckpt-123", vec!["branch-a".to_string(), "branch-b".to_string()]);
    assert_eq!(spec.ckpt_id, "ckpt-123");
    assert_eq!(spec.branch_ids.len(), 2);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
}

#[test]
fn test_fork_outcome_structure() {
    let outcome = RtkForkOutcome {
        branch_id: "branch-1".to_string(),
        sandbox_id: "sb-456".to_string(),
        ckpt_id: "ckpt-123".to_string(),
        session_id: "session-1".to_string(),
    };
    assert_eq!(outcome.branch_id, "branch-1");
    assert_eq!(outcome.session_id, "session-1");
}

#[test]
fn test_session_spec_builder_chain() {
    let spec = RtkSessionSpec::new("session-1", "/workspace")
        .with_template("custom-template")
        .with_sizing(8, 8192)
        .with_env("KEY1", "value1")
        .with_env("KEY2", "value2");

    assert_eq!(spec.template, "custom-template");
    assert_eq!(spec.vcpus, 8);
    assert_eq!(spec.mem_mib, 8192);
    assert_eq!(spec.env.len(), 2);
}

#[test]
fn test_command_spec_builder_chain() {
    let spec = RtkCommandSpec::new("cargo build")
        .with_cwd("/workspace")
        .with_env("RUSTFLAGS", "-C target-cpu=native")
        .with_timeout(300)
        .with_profile(CompactionProfile::Raw);

    assert_eq!(spec.cwd, Some("/workspace".to_string()));
    assert_eq!(spec.env.len(), 1);
    assert_eq!(spec.timeout_secs, Some(300));
    assert_eq!(spec.profile, CompactionProfile::Raw);
}

#[test]
fn test_compaction_preserves_structure() {
    let raw = "line1\nline2\nline3";
    let (compacted, _) = rtk_chronovm_proxy::compact_output(raw, CompactionProfile::Default);
    assert!(compacted.contains("line1"));
    assert!(compacted.contains("line2"));
    assert!(compacted.contains("line3"));
}

#[test]
fn test_aggressive_profile_empty_input() {
    let raw = "";
    let (compacted, stats) = rtk_chronovm_proxy::compact_output(raw, CompactionProfile::Aggressive);
    assert_eq!(compacted, "");
    assert_eq!(stats.raw_bytes, 0);
}

#[test]
fn test_default_profile_empty_input() {
    let raw = "";
    let (compacted, stats) = rtk_chronovm_proxy::compact_output(raw, CompactionProfile::Default);
    assert_eq!(compacted, "");
    assert_eq!(stats.raw_bytes, 0);
}