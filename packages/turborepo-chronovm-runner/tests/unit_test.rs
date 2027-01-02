use turborepo_chronovm_runner::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_turbo_command, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, encode_base64, extract_checkpoint_id, extract_exit_code,
    is_timeout_exit, map_status_error, shell_quote, ChronoVmConfig, ChronoVmEngine,
    ChronoVmTurboRunner, CreateSandboxRequest, Error, ErrorKind, ExecOutcome,
    ExecResponse, PrepareMonorepoRequest, TurboCacheSnapshot, TurboFanoutReport, TurboRunner,
    TurboSizing, TurboTaskOutcome, TurboTaskSpec, WorkspaceRecord, API_KEY_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_VCPUS, UNKNOWN_EXIT_CODE,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn runner() -> ChronoVmTurboRunner {
    ChronoVmTurboRunner::new(engine())
}

fn sample_snapshot() -> TurboCacheSnapshot {
    TurboCacheSnapshot::new("acme-monorepo", "ckpt-1", "sha256:lock")
}

#[test]
fn sample_task_helper_builds_filter_spec() {
    let spec = TurboTaskSpec::new("build").with_filter("@acme/web");
    assert_eq!(spec.task_name, "build");
    assert_eq!(spec.package_filter, "@acme/web");
}

// ---------------------------------------------------------------------------
// build_turbo_command tests
// ---------------------------------------------------------------------------

#[test]
fn turbo_command_basic_form() {
    let cmd = build_turbo_command("build", "", &[]).expect("cmd");
    assert_eq!(cmd, "turbo run 'build'");
}

#[test]
fn turbo_command_emits_filter_flag() {
    let cmd = build_turbo_command("build", "@acme/web", &[]).expect("cmd");
    assert_eq!(cmd, "turbo run 'build' --filter='@acme/web'");
}

#[test]
fn turbo_command_appends_extra_args_quoted() {
    let cmd = build_turbo_command(
        "test",
        "./packages/*",
        &["--since=main".to_string(), "--output-logs=none".to_string()],
    )
    .expect("cmd");
    assert_eq!(
        cmd,
        "turbo run 'test' --filter='./packages/*' '--since=main' '--output-logs=none'"
    );
}

#[test]
fn turbo_command_trims_task_and_filter() {
    let cmd = build_turbo_command("  build  ", "  @acme/web  ", &[]).expect("cmd");
    assert_eq!(cmd, "turbo run 'build' --filter='@acme/web'");
}

#[test]
fn turbo_command_rejects_blank_task_name() {
    assert!(matches!(
        build_turbo_command("   ", "", &[]),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn turbo_command_quotes_special_chars_in_filter() {
    let cmd = build_turbo_command("build", "@acme/it's", &[]).expect("cmd");
    assert!(cmd.contains(r#"--filter='@acme/it'\''s'"#));
}

#[test]
fn turbo_command_blank_filter_omits_flag() {
    let cmd = build_turbo_command("lint", "   ", &[]).expect("cmd");
    assert_eq!(cmd, "turbo run 'lint'");
}

// ---------------------------------------------------------------------------
// TurboTaskSpec tests
// ---------------------------------------------------------------------------

#[test]
fn task_spec_new_defaults() {
    let spec = TurboTaskSpec::new("build");
    assert_eq!(spec.task_name, "build");
    assert!(spec.package_filter.is_empty());
    assert!(spec.extra_args.is_empty());
    assert!(spec.cwd.is_none());
    assert!(spec.env.is_empty());
    assert!(spec.timeout_secs.is_none());
    assert_eq!(spec.env_len(), 0);
}

#[test]
fn task_spec_builders_chain() {
    let spec = TurboTaskSpec::new("test")
        .with_filter("@acme/web")
        .with_extra_args(vec!["--verbose".to_string()])
        .with_cwd("/workspace/packages/web")
        .with_env("NODE_ENV", "test")
        .with_timeout(120);
    assert_eq!(spec.package_filter, "@acme/web");
    assert_eq!(spec.extra_args, vec!["--verbose".to_string()]);
    assert_eq!(spec.cwd.as_deref(), Some("/workspace/packages/web"));
    assert_eq!(spec.env_len(), 1);
    assert_eq!(spec.timeout_secs, Some(120));
}

#[test]
fn task_spec_validation_success() {
    assert!(TurboTaskSpec::new("build").validate().is_ok());
    assert!(TurboTaskSpec::new("build")
        .with_filter("@acme/web")
        .with_timeout(60)
        .validate()
        .is_ok());
}

#[test]
fn task_spec_rejects_blank_task_name() {
    assert!(matches!(
        TurboTaskSpec::new("   ").validate(),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn task_spec_rejects_zero_timeout() {
    assert!(matches!(
        TurboTaskSpec::new("build").with_timeout(0).validate(),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn task_spec_to_command_matches_turbo_cli() {
    let spec = TurboTaskSpec::new("build").with_filter("@acme/web");
    assert_eq!(spec.to_command().expect("cmd"), "turbo run 'build' --filter='@acme/web'");
}

#[test]
fn task_spec_to_command_propagates_validation() {
    assert!(matches!(TurboTaskSpec::new("").to_command(), Err(Error::Invalid(_))));
}

#[test]
fn task_spec_wrapped_command_includes_cwd_and_env() {
    let spec = TurboTaskSpec::new("build")
        .with_filter("@acme/web")
        .with_cwd("/workspace")
        .with_env("NODE_ENV", "production");
    let cmd = spec.to_wrapped_command().expect("cmd");
    assert_eq!(
        cmd,
        "cd '/workspace' && export 'NODE_ENV'='production' && turbo run 'build' --filter='@acme/web'"
    );
}

#[test]
fn task_spec_wrapped_command_minimal_form() {
    let spec = TurboTaskSpec::new("lint");
    assert_eq!(spec.to_wrapped_command().expect("cmd"), "turbo run 'lint'");
}

#[test]
fn task_spec_serde_roundtrip() {
    let spec = TurboTaskSpec::new("test")
        .with_filter("./packages/*")
        .with_env("CI", "1")
        .with_timeout(30);
    let json = serde_json::to_string(&spec).expect("json");
    let parsed: TurboTaskSpec = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, spec);
}

// ---------------------------------------------------------------------------
// TurboCacheSnapshot tests
// ---------------------------------------------------------------------------

#[test]
fn snapshot_new_sets_fields() {
    let snap = TurboCacheSnapshot::new("ws", "ckpt", "hash");
    assert_eq!(snap.workspace_id, "ws");
    assert_eq!(snap.checkpoint_id, "ckpt");
    assert_eq!(snap.lockfile_hash, "hash");
}

#[test]
fn snapshot_validation_success() {
    assert!(sample_snapshot().validate().is_ok());
}

#[test]
fn snapshot_rejects_blank_workspace_id() {
    let snap = TurboCacheSnapshot::new("  ", "ckpt", "hash");
    assert!(matches!(snap.validate(), Err(Error::Invalid(_))));
}

#[test]
fn snapshot_rejects_blank_checkpoint_id() {
    let snap = TurboCacheSnapshot::new("ws", "", "hash");
    assert!(matches!(snap.validate(), Err(Error::Invalid(_))));
}

#[test]
fn snapshot_rejects_blank_lockfile_hash() {
    let snap = TurboCacheSnapshot::new("ws", "ckpt", "  ");
    assert!(matches!(snap.validate(), Err(Error::Invalid(_))));
}

#[test]
fn snapshot_lockfile_match_helper() {
    let snap = sample_snapshot();
    assert!(snap.matches_lockfile("sha256:lock"));
    assert!(!snap.matches_lockfile("sha256:other"));
}

#[test]
fn snapshot_serde_roundtrip() {
    let snap = sample_snapshot();
    let json = serde_json::to_string(&snap).expect("json");
    let parsed: TurboCacheSnapshot = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, snap);
}

// ---------------------------------------------------------------------------
// TurboTaskOutcome tests
// ---------------------------------------------------------------------------

#[test]
fn outcome_success_helper() {
    let ok = TurboTaskOutcome {
        package_filter: "@acme/web".to_string(),
        task_name: "build".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 42,
    };
    assert!(ok.is_success());
    assert!(!TurboTaskOutcome { exit_code: 1, ..ok.clone() }.is_success());
}

#[test]
fn outcome_serde_roundtrip() {
    let outcome = TurboTaskOutcome {
        package_filter: "@acme/web".to_string(),
        task_name: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 1234,
    };
    let json = serde_json::to_string(&outcome).expect("json");
    let parsed: TurboTaskOutcome = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, outcome);
}

// ---------------------------------------------------------------------------
// TurboFanoutReport tests
// ---------------------------------------------------------------------------

fn outcome(exit_code: i32) -> TurboTaskOutcome {
    TurboTaskOutcome {
        package_filter: String::new(),
        task_name: "build".to_string(),
        sandbox_id: "sbx".to_string(),
        exit_code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    }
}

#[test]
fn report_tallies_mixed_outcomes() {
    let report = TurboFanoutReport::from_outcomes(
        "ckpt-1",
        vec![outcome(0), outcome(0), outcome(1), outcome(2)],
    );
    assert_eq!(report.checkpoint_id, "ckpt-1");
    assert_eq!(report.total(), 4);
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 2);
    assert!(!report.all_passed());
}

#[test]
fn report_all_passed_true_when_every_task_ok() {
    let report = TurboFanoutReport::from_outcomes("ckpt-1", vec![outcome(0), outcome(0)]);
    assert!(report.all_passed());
    assert_eq!(report.failed, 0);
}

#[test]
fn report_all_passed_false_when_empty() {
    let report = TurboFanoutReport::from_outcomes("ckpt-1", vec![]);
    assert!(!report.all_passed());
    assert_eq!(report.total(), 0);
    assert_eq!(report.passed, 0);
    assert_eq!(report.failed, 0);
}

#[test]
fn report_serde_roundtrip() {
    let report = TurboFanoutReport::from_outcomes("ckpt-1", vec![outcome(0), outcome(1)]);
    let json = serde_json::to_string(&report).expect("json");
    let parsed: TurboFanoutReport = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, report);
}

// ---------------------------------------------------------------------------
// TurboSizing tests
// ---------------------------------------------------------------------------

#[test]
fn sizing_default_values() {
    let sizing = TurboSizing::default();
    assert_eq!(sizing.vcpus, DEFAULT_VCPUS);
    assert_eq!(sizing.mem_mib, DEFAULT_MEM_MIB);
    assert!(sizing.validate().is_ok());
}

#[test]
fn sizing_rejects_zero_vcpus() {
    assert!(matches!(
        TurboSizing { vcpus: 0, mem_mib: 2048 }.validate(),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn sizing_rejects_zero_mem() {
    assert!(matches!(
        TurboSizing { vcpus: 2, mem_mib: 0 }.validate(),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn sizing_clamped_caps_at_32_vcpus() {
    let sizing = TurboSizing { vcpus: 96, mem_mib: 4096 };
    let clamped = sizing.clamped();
    assert_eq!(clamped.vcpus, MAX_FANOUT_VCPUS);
    assert_eq!(clamped.mem_mib, 4096);
}

#[test]
fn sizing_clamped_passes_through_small_values() {
    let sizing = TurboSizing { vcpus: 4, mem_mib: 2048 };
    assert_eq!(sizing.clamped(), sizing);
}

#[test]
fn sizing_serde_roundtrip() {
    let sizing = TurboSizing { vcpus: 8, mem_mib: 4096 };
    let json = serde_json::to_string(&sizing).expect("json");
    let parsed: TurboSizing = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, sizing);
}

// ---------------------------------------------------------------------------
// PrepareMonorepoRequest tests
// ---------------------------------------------------------------------------

#[test]
fn prepare_request_new_uses_defaults() {
    let req = PrepareMonorepoRequest::new("ws", "sha256:lock");
    assert_eq!(req.workspace_id, "ws");
    assert_eq!(req.template, DEFAULT_TEMPLATE);
    assert_eq!(req.lockfile_hash, "sha256:lock");
    assert!(req.validate().is_ok());
}

#[test]
fn prepare_request_rejects_blank_workspace_id() {
    let req = PrepareMonorepoRequest::new("  ", "hash");
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn prepare_request_rejects_blank_template() {
    let req = PrepareMonorepoRequest {
        template: " ".to_string(),
        ..PrepareMonorepoRequest::new("ws", "hash")
    };
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn prepare_request_rejects_blank_lockfile_hash() {
    let req = PrepareMonorepoRequest::new("ws", "  ");
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn prepare_request_rejects_bad_sizing() {
    let req = PrepareMonorepoRequest {
        sizing: TurboSizing { vcpus: 0, mem_mib: 2048 },
        ..PrepareMonorepoRequest::new("ws", "hash")
    };
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn prepare_request_serde_roundtrip() {
    let req = PrepareMonorepoRequest::new("ws", "sha256:lock");
    let json = serde_json::to_string(&req).expect("json");
    let parsed: PrepareMonorepoRequest = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, req);
}

// ---------------------------------------------------------------------------
// ChronoVmConfig tests
// ---------------------------------------------------------------------------

#[test]
fn config_normalizes_base_url() {
    let cfg = ChronoVmConfig::new("https://example.com///", "k");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(cfg.workspace_dir, "/workspace");
}

#[test]
fn config_builders_override_defaults() {
    let cfg = ChronoVmConfig::new("https://example.com", "k")
        .with_template("turbo-agent")
        .with_vcpus(8)
        .with_mem_mib(4096)
        .with_workspace_dir("/repo");
    assert_eq!(cfg.template, "turbo-agent");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workspace_dir, "/repo");
}

#[test]
fn config_from_lookup_filters_empty_values() {
    assert_eq!(ChronoVmConfig::from_lookup(API_KEY_ENV).as_deref(), None);
    assert_eq!(ChronoVmConfig::from_lookup("DEFINITELY_UNSET_XYZ"), None);
}

#[test]
fn config_from_env_requires_api_key() {
    // Safe when CHRONOVM_API_KEY is unset; when set, from_env must succeed.
    if std::env::var_os(API_KEY_ENV).is_none() {
        assert!(matches!(ChronoVmConfig::from_env(), Err(Error::MissingApiKey)));
    } else {
        assert!(ChronoVmConfig::from_env().is_ok());
    }
}

// ---------------------------------------------------------------------------
// Shell quoting / env wrapping tests
// ---------------------------------------------------------------------------

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    assert_eq!(shell_quote("hello"), "'hello'");
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn build_env_export_wraps_posix_export() {
    assert_eq!(build_env_export("NODE_ENV", "test"), "export 'NODE_ENV'='test'");
    assert_eq!(build_env_export("MSG", "it's"), r"export 'MSG'='it'\''s'");
}

#[test]
fn build_env_and_cwd_command_full_form() {
    let cmd = build_env_and_cwd_command(
        "turbo run build",
        Some("/workspace"),
        &[("NODE_ENV", "production")],
    );
    assert_eq!(
        cmd,
        "cd '/workspace' && export 'NODE_ENV'='production' && turbo run build"
    );
}

#[test]
fn build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("turbo run lint", None, &[("CI", "1")]);
    assert_eq!(cmd, "export 'CI'='1' && turbo run lint");
}

#[test]
fn build_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("pwd", Some("/tmp"), &[]);
    assert_eq!(cmd, "cd '/tmp' && pwd");
}

#[test]
fn build_env_and_cwd_command_ignores_blank_cwd_and_empty_env() {
    assert_eq!(build_env_and_cwd_command("pwd", Some("  "), &[]), "pwd");
    assert_eq!(build_env_and_cwd_command("pwd", None, &[]), "pwd");
}

#[test]
fn build_command_with_timeout_cd_wraps_timeout() {
    let cmd = build_command_with_timeout("pwd", Some("/tmp"), Some(10));
    assert!(cmd.starts_with("timeout 10 sh -c '"));
    assert!(cmd.contains("cd"));
    assert!(cmd.contains("/tmp"));
    assert!(cmd.contains("pwd"));
}

#[test]
fn build_command_with_timeout_ignores_blank_cwd_and_zero_timeout() {
    assert_eq!(build_command_with_timeout("pwd", Some("  "), None), "pwd");
    assert_eq!(build_command_with_timeout("pwd", None, Some(0)), "pwd");
}

#[test]
fn build_wrapped_command_uses_turbo_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains(r#"printf '\n__TURBO_CVM_EXIT__:%s\n' "$__rc""#));
}

#[test]
fn build_file_scripts_quote_paths() {
    let write = build_write_file_script("/tmp/a b", "aGVsbG8=");
    assert!(write.contains("mkdir -p \"$(dirname '/tmp/a b')\""));
    assert!(write.contains("base64 -d > '/tmp/a b'"));
    assert_eq!(build_read_file_script("/tmp/a b"), "base64 '/tmp/a b'");
    assert_eq!(build_mkdir_script("/tmp/a b"), "mkdir -p '/tmp/a b'");
}

// ---------------------------------------------------------------------------
// Sentinel extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_exit_code_prefers_turbo_sentinel_and_strips_lines() {
    let raw = format!("before\n{EXIT_SENTINEL_PREFIX}7\n__CMD_DONE__:3\nafter");
    let (clean, code) = extract_exit_code(&raw);
    assert_eq!(code, 7);
    assert_eq!(clean, "before\nafter\n");
}

#[test]
fn extract_exit_code_defaults_to_zero_when_absent() {
    let (clean, code) = extract_exit_code("hello\nworld");
    assert_eq!(code, 0);
    assert_eq!(clean, "hello\nworld\n");
}

#[test]
fn extract_exit_code_ignores_malformed_codes() {
    let (clean, code) = extract_exit_code("ok\n__TURBO_CVM_EXIT__:nope");
    assert_eq!(code, 0);
    assert_eq!(clean, "ok\n");
}

#[test]
fn extract_exit_code_uses_cmd_done_fallback() {
    let (clean, code) = extract_exit_code("out\n__CMD_DONE__:5");
    assert_eq!(code, 5);
    assert_eq!(clean, "out\n");
}

#[test]
fn extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert!(clean.is_empty());
}

// ---------------------------------------------------------------------------
// Base64 tests
// ---------------------------------------------------------------------------

#[test]
fn base64_roundtrip_and_lenient_decode() {
    let bytes = b"hello turborepo\n";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
    assert_eq!(decode_base64_lenient(" aGVsbG8=").as_deref(), Some(b"hello".as_slice()));
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
}

#[test]
fn base64_decode_rejects_garbage() {
    assert_eq!(decode_base64_lenient("not base64!!"), None);
}

#[test]
fn base64_strips_embedded_newlines() {
    let bytes = b"x".repeat(30);
    let encoded = encode_base64(&bytes);
    let wrapped = format!("{}\n{}", &encoded[..10], &encoded[10..]);
    assert_eq!(decode_base64_lenient(&wrapped).as_deref(), Some(&bytes[..]));
}

// ---------------------------------------------------------------------------
// ExecOutcome / ExecResponse tests
// ---------------------------------------------------------------------------

#[test]
fn exec_outcome_success_helper() {
    assert!(ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    }
    .is_success());
    assert!(!ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 1,
    }
    .is_success());
}

#[test]
fn daemon_exec_prefers_clean_stdout() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"daemon":{"clean_stdout":"clean","stdout":"raw","stderr":"bad","exit_code":9}}"#,
    )
    .expect("parse");
    assert_eq!(resp.raw_stdout(), "clean");
    assert_eq!(resp.raw_stderr(), "bad");
    assert_eq!(resp.daemon_exit_code(), 9);
}

#[test]
fn exec_response_into_outcome_uses_sentinel() {
    let stdout = format!("real output\n{EXIT_SENTINEL_PREFIX}0\n");
    let resp: ExecResponse = serde_json::from_str(&serde_json::json!({
        "stdout": stdout,
        "exit_code": 1,
    })
    .to_string())
    .expect("parse");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.stdout, "real output\n");
}

#[test]
fn exec_response_into_outcome_falls_back_to_daemon_code() {
    let resp: ExecResponse = serde_json::from_str(r#"{"stdout":"plain","exit_code":3}"#)
        .expect("parse");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 3);
    assert_eq!(outcome.stdout, "plain\n");
}

#[test]
fn exec_response_empty_defaults() {
    let resp: ExecResponse = serde_json::from_str("{}").expect("parse");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 0);
    assert!(outcome.stdout.is_empty());
    assert!(outcome.stderr.is_empty());
}

#[test]
fn is_timeout_exit_covers_124_and_137() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// Checkpoint extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_checkpoint_id_reads_daemon_first() {
    let resp = serde_json::json!({"daemon": {"ckpt_id": "ckpt-d"}, "ckpt_id": "ckpt-top"});
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-d"));
}

#[test]
fn extract_checkpoint_id_falls_back_to_top_level() {
    let resp = serde_json::json!({"checkpoint_id": "ckpt-t"});
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-t"));
}

#[test]
fn extract_checkpoint_id_returns_none_when_missing() {
    let resp = serde_json::json!({"other": "value"});
    assert_eq!(extract_checkpoint_id(&resp), None);
}

#[test]
fn extract_checkpoint_id_skips_empty_strings() {
    let resp = serde_json::json!({"ckpt_id": "", "id": "ckpt-real"});
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-real"));
}

// ---------------------------------------------------------------------------
// Error mapping tests
// ---------------------------------------------------------------------------

#[test]
fn map_status_error_maps_auth_codes() {
    let status = reqwest::StatusCode::from_u16(401).expect("status");
    assert!(matches!(map_status_error(status, "nope", "exec"), Error::Denied(_)));
    let status = reqwest::StatusCode::from_u16(403).expect("status");
    assert!(matches!(map_status_error(status, "nope", "exec"), Error::Denied(_)));
}

#[test]
fn map_status_error_maps_not_found_and_conflict() {
    let status = reqwest::StatusCode::from_u16(404).expect("status");
    assert!(matches!(map_status_error(status, "gone", "destroy"), Error::Unavailable(_)));
    let status = reqwest::StatusCode::from_u16(409).expect("status");
    assert!(matches!(map_status_error(status, "clash", "fork"), Error::Invalid(_)));
}

#[test]
fn map_status_error_maps_throttling() {
    let status = reqwest::StatusCode::from_u16(429).expect("status");
    assert!(matches!(map_status_error(status, "slow", "exec"), Error::Unavailable(_)));
    let status = reqwest::StatusCode::from_u16(503).expect("status");
    assert!(matches!(map_status_error(status, "down", "exec"), Error::Unavailable(_)));
}

#[test]
fn map_status_error_generic_falls_to_http() {
    let status = reqwest::StatusCode::from_u16(500).expect("status");
    assert!(matches!(map_status_error(status, "boom", "exec"), Error::Http { .. }));
}

#[test]
fn error_kind_classification_covers_variants() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Unsupported("x".into()).kind(), ErrorKind::Unsupported);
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
}

#[test]
fn error_kind_display_strings() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn error_display_messages_include_context() {
    let err = Error::Http {
        operation: "exec",
        message: "boom".to_string(),
    };
    assert_eq!(err.to_string(), "ChronoVM exec failed: boom");
    let err = Error::MissingApiKey;
    assert!(err.to_string().contains(API_KEY_ENV));
}

// ---------------------------------------------------------------------------
// Engine offline tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn engine_tracks_registered_names_offline() {
    let engine = engine();
    engine.register_sandbox("ws-a", "sbx-a".to_string()).await;
    engine.register_sandbox("ws-b", "sbx-b".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(
        engine.tracked_sandbox_names().await,
        vec!["ws-a".to_string(), "ws-b".to_string()]
    );
}

#[tokio::test]
async fn engine_resolve_falls_back_to_name() {
    let engine = engine();
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
}

#[tokio::test]
async fn engine_unregister_take_removes_entry() {
    let engine = engine();
    engine.register_sandbox("ws", "sbx".to_string()).await;
    assert_eq!(
        engine.unregister_take_sandbox("ws").await.as_deref(),
        Some("sbx")
    );
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    assert_eq!(engine.unregister_take_sandbox("ws").await, None);
}

#[tokio::test]
async fn engine_clone_for_parallel_has_isolated_registry() {
    let engine = engine();
    engine.register_sandbox("parent", "sbx-p".to_string()).await;
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("child", "sbx-c".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(clone.tracked_sandbox_count().await, 1);
    // Clones share config.
    assert_eq!(clone.config().base_url, engine.config().base_url);
}

#[tokio::test]
async fn engine_from_api_key_uses_default_url() {
    let engine = ChronoVmEngine::from_api_key("test-key").expect("engine");
    assert_eq!(engine.config().base_url, DEFAULT_BASE_URL);
    assert_eq!(engine.config().api_key, "test-key");
}

#[tokio::test]
async fn engine_destroy_all_offline_is_noop_ok() {
    // No sandboxes registered: no HTTP calls, Ok(()).
    let engine = engine();
    assert!(engine.destroy_all_sandboxes().await.is_ok());
}

// ---------------------------------------------------------------------------
// Runner offline tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn runner_prepare_validation_offline() {
    let runner = runner();
    assert!(matches!(
        runner
            .prepare_monorepo(&PrepareMonorepoRequest::new("  ", "hash"))
            .await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn runner_file_ops_reject_unknown_workspace() {
    let runner = runner();
    assert!(matches!(
        runner.put_workspace_file("nope", "/tmp/x", b"x").await,
        Err(Error::State(_))
    ));
    assert!(matches!(
        runner.get_workspace_file("nope", "/tmp/x").await,
        Err(Error::State(_))
    ));
}

#[tokio::test]
async fn runner_file_ops_reject_blank_paths_offline() {
    let runner = runner();
    assert!(matches!(
        runner.put_workspace_file("", "/tmp/x", b"x").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        runner.put_workspace_file("ws", "  ", b"x").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        runner.get_workspace_file("ws", "").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn runner_run_task_validates_spec_before_lookup() {
    let runner = runner();
    // Spec validation happens first, so a blank task is Invalid even for an
    // unknown workspace.
    assert!(matches!(
        runner.run_turbo_task("nope", &TurboTaskSpec::new("")).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn runner_run_task_rejects_unknown_workspace() {
    let runner = runner();
    assert!(matches!(
        runner
            .run_turbo_task("nope", &TurboTaskSpec::new("build"))
            .await,
        Err(Error::State(_))
    ));
}

#[tokio::test]
async fn runner_snapshot_rejects_unknown_workspace() {
    let runner = runner();
    assert!(matches!(
        runner.snapshot_warm_cache("nope").await,
        Err(Error::State(_))
    ));
}

#[tokio::test]
async fn runner_fanout_validates_snapshot_offline() {
    let runner = runner();
    let sizing = TurboSizing::default();
    let bad = TurboCacheSnapshot::new("ws", " ", "hash");
    assert!(matches!(
        runner.fanout_tasks_cow(&bad, &[TurboTaskSpec::new("build")], &sizing).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn runner_fanout_rejects_empty_task_list() {
    let runner = runner();
    let snap = sample_snapshot();
    assert!(matches!(
        runner.fanout_tasks_cow(&snap, &[], &TurboSizing::default()).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn runner_fanout_rejects_blank_task_in_list() {
    let runner = runner();
    let snap = sample_snapshot();
    assert!(matches!(
        runner
            .fanout_tasks_cow(&snap, &[TurboTaskSpec::new("")], &TurboSizing::default())
            .await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn runner_teardown_unknown_workspace_is_idempotent() {
    let runner = runner();
    // Unknown workspace: registry miss, no HTTP call, Ok(()).
    assert!(runner.teardown_workspace("never-prepared").await.is_ok());
    assert!(runner.teardown_all().await.is_ok());
    assert_eq!(runner.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn runner_tracked_workspace_count_starts_zero() {
    let runner = runner();
    assert_eq!(runner.tracked_workspace_count().await, 0);
    assert!(runner.get_workspace("nope").await.is_none());
}

#[tokio::test]
async fn runner_register_workspace_manually_for_state_tests() {
    let runner = runner();
    // Simulate a prepared workspace by registering on the engine + inspecting
    // via get_workspace after prepare tracks it. prepare requires HTTP, so we
    // verify the record shape through WorkspaceRecord directly.
    let rec = WorkspaceRecord {
        sandbox_id: "sbx-1".to_string(),
        lockfile_hash: "sha256:lock".to_string(),
        sleeping: false,
        branches: vec!["acme-fanout-0".to_string()],
    };
    assert_eq!(rec.sandbox_id, "sbx-1");
    assert_eq!(rec.branches, vec!["acme-fanout-0".to_string()]);
    let _ = runner;
}

#[tokio::test]
async fn runner_freeze_rejects_unknown_workspace() {
    let runner = runner();
    assert!(matches!(
        runner.freeze_warm_cache("nope").await,
        Err(Error::State(_))
    ));
}

#[tokio::test]
async fn runner_wake_rejects_unknown_workspace() {
    let runner = runner();
    assert!(matches!(
        runner.wake_warm_cache("nope").await,
        Err(Error::State(_))
    ));
}

#[tokio::test]
async fn runner_from_api_key_succeeds() {
    let runner = ChronoVmTurboRunner::from_api_key("test-key").expect("runner");
    assert_eq!(runner.engine().config().base_url, DEFAULT_BASE_URL);
    let arc_runner = ChronoVmTurboRunner::arc(engine());
    let _: &ChronoVmEngine = arc_runner.engine();
}

#[tokio::test]
async fn runner_trait_object_is_send_sync() {
    fn assert_send_sync<T: TurboRunner + Send + Sync>() {}
    assert_send_sync::<ChronoVmTurboRunner>();
}

#[tokio::test]
async fn create_sandbox_request_serializes_template_fields() {
    let req = CreateSandboxRequest {
        template: "ckpt-1".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let json = serde_json::to_value(&req).expect("json");
    assert_eq!(json["template"], "ckpt-1");
    assert_eq!(json["vcpus"], 4);
    assert_eq!(json["mem_mib"], 4096);
}

#[tokio::test]
async fn daemon_exec_serde_allows_partial_payloads() {
    let resp: ExecResponse = serde_json::from_str(r#"{"daemon":{"stdout":"raw"}}"#)
        .expect("parse");
    assert_eq!(resp.raw_stdout(), "raw");
    assert!(resp.raw_stderr().is_empty());
    assert_eq!(resp.daemon_exit_code(), UNKNOWN_EXIT_CODE);
}

#[test]
fn workspace_record_equality() {
    let a = WorkspaceRecord {
        sandbox_id: "sbx".to_string(),
        lockfile_hash: "h".to_string(),
        sleeping: false,
        branches: vec![],
    };
    let b = a.clone();
    assert_eq!(a, b);
    let c = WorkspaceRecord { sleeping: true, ..b };
    assert_ne!(a, c);
}

#[test]
fn cmd_done_constant_value() {
    assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
}