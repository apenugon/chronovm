use nushell_chronovm_plugin::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, ChronoVmEngine, ChronoVmNu, ChronoVmNuPlugin, CreateSandboxRequest, DaemonExec,
    Error, ErrorKind, ExecOutcome, ExecResponse, NuCommandSpec, NuExecRow, NuPluginArgs,
    NuPluginCommand, NuSandboxRow, NuSwarmReport, DEFAULT_BASE_URL, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn plugin() -> ChronoVmNuPlugin {
    ChronoVmNuPlugin::new(engine())
}

fn sample_spec() -> NuCommandSpec {
    NuCommandSpec::new("echo hello")
        .with_cwd("/workspace")
        .with_env_var("FOO", "bar")
        .with_timeout(30)
}

fn sample_exec_row() -> NuExecRow {
    NuExecRow {
        sandbox_name: "test-1".to_string(),
        exit_code: 0,
        ok: true,
        stdout: "hello\n".to_string(),
        stderr: String::new(),
        duration_ms: 42,
    }
}

// ---------------------------------------------------------------------------
// NuCommandSpec tests
// ---------------------------------------------------------------------------

#[test]
fn command_spec_new_minimal() {
    let spec = NuCommandSpec::new("ls");
    assert_eq!(spec.command, "ls");
    assert!(spec.cwd.is_none());
    assert!(spec.env.is_none());
    assert!(spec.timeout_secs.is_none());
}

#[test]
fn command_spec_builders_chain() {
    let spec = sample_spec();
    assert_eq!(spec.command, "echo hello");
    assert_eq!(spec.cwd.as_deref(), Some("/workspace"));
    assert_eq!(spec.env.as_ref().and_then(|m| m.get("FOO")).map(String::as_str), Some("bar"));
    assert_eq!(spec.timeout_secs, Some(30));
}

#[test]
fn command_spec_validation_accepts_valid() {
    assert!(sample_spec().validate().is_ok());
    assert!(NuCommandSpec::new("ls").validate().is_ok());
}

#[test]
fn command_spec_validation_rejects_blank_command() {
    let spec = NuCommandSpec::new("   ");
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn command_spec_validation_rejects_zero_timeout() {
    let spec = NuCommandSpec::new("ls").with_timeout(0);
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn command_spec_env_prefix_empty_when_no_env() {
    let spec = NuCommandSpec::new("ls");
    assert_eq!(spec.env_prefix(), "");
}

#[test]
fn command_spec_env_prefix_sorted_and_quoted() {
    let spec = NuCommandSpec::new("cmd")
        .with_env_var("B", "2")
        .with_env_var("A", "1");
    let prefix = spec.env_prefix();
    assert!(prefix.contains("'A=1'"), "should contain A: {prefix}");
    assert!(prefix.contains("'B=2'"), "should contain B: {prefix}");
    assert!(prefix.find("'A=1'").unwrap() < prefix.find("'B=2'").unwrap());
}

#[test]
fn command_spec_env_prefix_skips_blank_keys_and_values() {
    let spec = NuCommandSpec::new("cmd")
        .with_env_var("", "v")
        .with_env_var("K", "");
    assert_eq!(spec.env_prefix(), "");
}

#[test]
fn command_spec_shell_command_honors_cwd() {
    let spec = NuCommandSpec::new("pwd").with_cwd("/tmp");
    let cmd = spec.shell_command();
    assert!(cmd.contains("cd"), "should contain cd: {cmd}");
    assert!(cmd.contains("/tmp"), "should contain /tmp: {cmd}");
    assert!(cmd.contains("pwd"), "should contain pwd: {cmd}");
}

#[test]
fn command_spec_shell_command_honors_env() {
    let spec = NuCommandSpec::new("ls").with_env_var("KEY", "val");
    let cmd = spec.shell_command();
    assert!(cmd.contains("KEY"), "should contain env var: {cmd}");
}

#[test]
fn command_spec_shell_command_honors_timeout() {
    let spec = NuCommandSpec::new("sleep 100").with_timeout(5);
    let cmd = spec.shell_command();
    assert!(cmd.starts_with("timeout 5"), "should start with timeout: {cmd}");
}

#[test]
fn command_spec_wrapped_command_has_sentinel() {
    let spec = NuCommandSpec::new("echo ok");
    let wrapped = spec.wrapped_command();
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX), "should contain sentinel: {wrapped}");
}

#[test]
fn command_spec_serde_roundtrip() {
    let spec = sample_spec();
    let json = serde_json::to_string(&spec).expect("json");
    let parsed: NuCommandSpec = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, spec);
}

// ---------------------------------------------------------------------------
// NuSandboxRow tests
// ---------------------------------------------------------------------------

#[test]
fn sandbox_row_created_sets_state() {
    let row = NuSandboxRow::created("test", "sbx-1", "coding-agent", 2, 2048);
    assert_eq!(row.sandbox_name, "test");
    assert_eq!(row.sandbox_id, "sbx-1");
    assert_eq!(row.template, "coding-agent");
    assert_eq!(row.vcpus, 2);
    assert_eq!(row.mem_mib, 2048);
    assert_eq!(row.state, "created");
}

#[test]
fn sandbox_row_with_state_changes_state() {
    let row = NuSandboxRow::created("test", "sbx-1", "tpl", 2, 2048)
        .with_state("sleeping");
    assert_eq!(row.state, "sleeping");
}

#[test]
fn sandbox_row_serde_roundtrip() {
    let row = NuSandboxRow::created("test", "sbx-1", "tpl", 2, 2048);
    let json = serde_json::to_string(&row).expect("json");
    let parsed: NuSandboxRow = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, row);
}

#[test]
fn sandbox_row_to_json() {
    let row = NuSandboxRow::created("test", "sbx-1", "tpl", 2, 2048);
    let json = row.to_json().expect("to_json");
    assert!(json.contains("\"sandbox_name\":\"test\""));
    assert!(json.contains("\"state\":\"created\""));
}

// ---------------------------------------------------------------------------
// NuExecRow tests
// ---------------------------------------------------------------------------

#[test]
fn exec_row_is_success() {
    assert!(sample_exec_row().is_success());
    let failed = NuExecRow {
        exit_code: 1,
        ok: false,
        ..sample_exec_row()
    };
    assert!(!failed.is_success());
}

#[test]
fn exec_row_trimmed_stdout_lines_strips_and_joins() {
    let row = NuExecRow {
        stdout: "  hello  \n\n  world \n".to_string(),
        ..sample_exec_row()
    };
    assert_eq!(row.trimmed_stdout_lines(), "hello\nworld");
}

#[test]
fn exec_row_trimmed_stdout_lines_empty_when_all_blank() {
    let row = NuExecRow {
        stdout: "  \n\t\n".to_string(),
        ..sample_exec_row()
    };
    assert_eq!(row.trimmed_stdout_lines(), "");
}

#[test]
fn exec_row_serde_roundtrip() {
    let row = sample_exec_row();
    let json = serde_json::to_string(&row).expect("json");
    let parsed: NuExecRow = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, row);
}

#[test]
fn exec_row_to_json() {
    let row = sample_exec_row();
    let json = row.to_json().expect("to_json");
    assert!(json.contains("\"sandbox_name\":\"test-1\""));
    assert!(json.contains("\"ok\":true"));
}

// ---------------------------------------------------------------------------
// NuSwarmReport tests
// ---------------------------------------------------------------------------

#[test]
fn swarm_report_from_rows_computes_tallies() {
    let rows = vec![
        sample_exec_row(),
        NuExecRow {
            exit_code: 1,
            ok: false,
            ..sample_exec_row()
        },
        sample_exec_row(),
    ];
    let report = NuSwarmReport::from_rows("ckpt-1", rows);
    assert_eq!(report.checkpoint_id, "ckpt-1");
    assert_eq!(report.rows.len(), 3);
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 1);
}

#[test]
fn swarm_report_all_passed_true_when_no_failures() {
    let rows = vec![sample_exec_row(), sample_exec_row()];
    let report = NuSwarmReport::from_rows("ckpt-1", rows);
    assert!(report.all_passed());
}

#[test]
fn swarm_report_all_passed_false_on_empty() {
    let report = NuSwarmReport::from_rows("ckpt-1", vec![]);
    assert!(!report.all_passed());
}

#[test]
fn swarm_report_all_passed_false_when_failures() {
    let rows = vec![
        sample_exec_row(),
        NuExecRow {
            exit_code: 2,
            ok: false,
            ..sample_exec_row()
        },
    ];
    let report = NuSwarmReport::from_rows("ckpt-1", rows);
    assert!(!report.all_passed());
}

#[test]
fn swarm_report_serde_roundtrip() {
    let rows = vec![sample_exec_row()];
    let report = NuSwarmReport::from_rows("ckpt-1", rows);
    let json = serde_json::to_string(&report).expect("json");
    let parsed: NuSwarmReport = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.checkpoint_id, report.checkpoint_id);
    assert_eq!(parsed.rows.len(), report.rows.len());
}

#[test]
fn swarm_report_to_json() {
    let rows = vec![sample_exec_row()];
    let report = NuSwarmReport::from_rows("ckpt-1", rows);
    let json = report.to_json().expect("to_json");
    assert!(json.contains("\"checkpoint_id\":\"ckpt-1\""));
    assert!(json.contains("\"passed\":1"));
}

// ---------------------------------------------------------------------------
// NuPluginCommand tests
// ---------------------------------------------------------------------------

#[test]
fn plugin_command_all_has_ten_variants() {
    assert_eq!(NuPluginCommand::all().len(), 10);
}

#[test]
fn plugin_command_as_str_covers_all() {
    assert_eq!(NuPluginCommand::Create.as_str(), "create");
    assert_eq!(NuPluginCommand::Exec.as_str(), "exec");
    assert_eq!(NuPluginCommand::Upload.as_str(), "upload");
    assert_eq!(NuPluginCommand::Download.as_str(), "download");
    assert_eq!(NuPluginCommand::Snapshot.as_str(), "snapshot");
    assert_eq!(NuPluginCommand::Fork.as_str(), "fork");
    assert_eq!(NuPluginCommand::SwarmFanout.as_str(), "swarm_fanout");
    assert_eq!(NuPluginCommand::Sleep.as_str(), "sleep");
    assert_eq!(NuPluginCommand::Wake.as_str(), "wake");
    assert_eq!(NuPluginCommand::Destroy.as_str(), "destroy");
}

#[test]
fn plugin_command_parse_accepts_all_variants() {
    for cmd in NuPluginCommand::all() {
        let parsed = NuPluginCommand::parse(cmd.as_str()).expect("parse");
        assert_eq!(parsed, cmd);
    }
}

#[test]
fn plugin_command_parse_is_case_insensitive() {
    let parsed = NuPluginCommand::parse("  EXEC  ").expect("parse");
    assert_eq!(parsed, NuPluginCommand::Exec);
}

#[test]
fn plugin_command_parse_rejects_unknown() {
    let result = NuPluginCommand::parse("bogus");
    assert!(matches!(result, Err(Error::Unsupported(_))));
}

#[test]
fn plugin_command_requires_sandbox_all_but_create() {
    for cmd in NuPluginCommand::all() {
        if cmd == NuPluginCommand::Create {
            assert!(!cmd.requires_sandbox());
        } else {
            assert!(cmd.requires_sandbox());
        }
    }
}

#[test]
fn plugin_command_validate_create_requires_template() {
    let args = std::collections::HashMap::new();
    assert!(matches!(
        NuPluginCommand::Create.validate(&args),
        Err(Error::Invalid(_))
    ));
    let mut args2 = std::collections::HashMap::new();
    args2.insert("template".to_string(), "coding-agent".to_string());
    assert!(NuPluginCommand::Create.validate(&args2).is_ok());
}

#[test]
fn plugin_command_validate_exec_requires_command() {
    let args = std::collections::HashMap::new();
    assert!(matches!(
        NuPluginCommand::Exec.validate(&args),
        Err(Error::Invalid(_))
    ));
    let mut args2 = std::collections::HashMap::new();
    args2.insert("command".to_string(), "ls".to_string());
    assert!(NuPluginCommand::Exec.validate(&args2).is_ok());
}

#[test]
fn plugin_command_validate_upload_download_require_path() {
    let args = std::collections::HashMap::new();
    assert!(matches!(
        NuPluginCommand::Upload.validate(&args),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        NuPluginCommand::Download.validate(&args),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn plugin_command_validate_fork_requires_checkpoint_id() {
    let args = std::collections::HashMap::new();
    assert!(matches!(
        NuPluginCommand::Fork.validate(&args),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn plugin_command_validate_swarm_fanout_requires_command() {
    let args = std::collections::HashMap::new();
    assert!(matches!(
        NuPluginCommand::SwarmFanout.validate(&args),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn plugin_command_serde_roundtrip() {
    let cmd = NuPluginCommand::SwarmFanout;
    let json = serde_json::to_string(&cmd).expect("json");
    assert_eq!(json, "\"swarm_fanout\"");
    let parsed: NuPluginCommand = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, cmd);
}

#[test]
fn plugin_command_to_json() {
    let json = NuPluginCommand::Create.to_json().expect("to_json");
    assert_eq!(json, "\"create\"");
}

// ---------------------------------------------------------------------------
// NuPluginArgs tests
// ---------------------------------------------------------------------------

#[test]
fn plugin_args_new_empty() {
    let args = NuPluginArgs::new("test");
    assert_eq!(args.sandbox_name, "test");
    assert!(args.args.is_empty());
}

#[test]
fn plugin_args_with_arg_inserts() {
    let args = NuPluginArgs::new("test").with_arg("key", "value");
    assert_eq!(args.arg("key"), Some("value"));
}

// ---------------------------------------------------------------------------
// Config tests
// ---------------------------------------------------------------------------

#[test]
fn config_normalizes_base_url() {
    assert_eq!(cfg().base_url, "https://example.com");
    assert_eq!(ChronoVmConfig::new(DEFAULT_BASE_URL, "k").base_url, DEFAULT_BASE_URL);
}

#[test]
fn config_builders_override_defaults() {
    let cfg = ChronoVmConfig::new(DEFAULT_BASE_URL, "k")
        .with_template("custom-template")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/work");
    assert_eq!(cfg.template, "custom-template");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workspace_dir, "/work");
}

#[test]
fn config_defaults_are_chronovm_conventions() {
    let cfg = ChronoVmConfig::new(DEFAULT_BASE_URL, "k");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(cfg.workspace_dir, "/workspace");
}

#[test]
fn config_from_lookup_filters_empty_values() {
    assert_eq!(ChronoVmConfig::from_lookup("NUSH_TEST_MISSING_KEY"), None);
}

#[test]
fn config_from_env_requires_api_key() {
    std::env::remove_var("CHRONOVM_API_KEY");
    assert!(matches!(
        ChronoVmConfig::from_env(),
        Err(Error::MissingApiKey)
    ));
}

// ---------------------------------------------------------------------------
// ExecOutcome / ExecResponse parsing tests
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
fn daemon_exec_falls_back_to_top_level() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"stdout":"out","stderr":"err","exit_code":4}"#).expect("parse");
    assert_eq!(resp.raw_stdout(), "out");
    assert_eq!(resp.raw_stderr(), "err");
    assert_eq!(resp.daemon_exit_code(), 4);
}

#[test]
fn exec_response_missing_fields_default_safely() {
    let resp: ExecResponse = serde_json::from_str("{}").expect("parse");
    assert_eq!(resp.raw_stdout(), "");
    assert_eq!(resp.raw_stderr(), "");
    assert_eq!(resp.daemon_exit_code(), 0);
}

#[test]
fn exec_response_into_outcome_uses_sentinel() {
    let resp: ExecResponse = serde_json::from_str(&format!(
        r#"{{"daemon":{{"clean_stdout":"hello\n{EXIT_SENTINEL_PREFIX}12\n","stderr":"warn"}}}}"#
    ))
    .expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 12);
    assert_eq!(out.stdout, "hello\n");
    assert_eq!(out.stderr, "warn");
}

#[test]
fn exec_response_into_outcome_without_sentinel_uses_daemon_code() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"daemon":{"stdout":"out","exit_code":5}}"#).expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 5);
    assert_eq!(out.stdout, "out\n");
}

#[test]
fn daemon_exec_struct_parses_nested_fields() {
    let d: DaemonExec = serde_json::from_str(
        r#"{"clean_stdout":"c","stdout":"s","stderr":"e","exit_code":3}"#,
    )
    .expect("parse");
    assert_eq!(d.clean_stdout.as_deref(), Some("c"));
    assert_eq!(d.stdout.as_deref(), Some("s"));
    assert_eq!(d.stderr.as_deref(), Some("e"));
    assert_eq!(d.exit_code, Some(3));
}

#[test]
fn create_sandbox_request_shape() {
    let v = serde_json::to_value(CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    })
    .expect("json");
    assert_eq!(v["template"], "coding-agent");
    assert_eq!(v["vcpus"], 2);
    assert_eq!(v["mem_mib"], 2048);
    assert!(v.get("vcpu").is_none());
    assert!(v.get("memory_mb").is_none());
}

// ---------------------------------------------------------------------------
// Shell quoting / command builder tests
// ---------------------------------------------------------------------------

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("it's"), "'it'\\''s'");
    assert_eq!(shell_quote("plain"), "'plain'");
    assert_eq!(shell_quote(""), "''");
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
    assert_eq!(build_command_with_timeout("ls", Some("/"), None), "cd '/' && ls");
}

#[test]
fn build_wrapped_command_uses_nushell_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains(r#"printf '\n__NU_CVM_EXIT__:%s\n' "$__rc""#));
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
// Sentinel / base64 / status mapping tests
// ---------------------------------------------------------------------------

#[test]
fn extract_exit_code_prefers_nushell_sentinel_and_strips_lines() {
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
    let (clean, code) = extract_exit_code("ok\n__NU_CVM_EXIT__:nope");
    assert_eq!(code, 0);
    assert_eq!(clean, "ok\n");
}

#[test]
fn extract_exit_code_uses_cmd_done_fallback() {
    let (_, code) = extract_exit_code("out\n__CMD_DONE__:42");
    assert_eq!(code, 42);
}

#[test]
fn base64_roundtrip_and_lenient_decode() {
    let bytes = b"hello nushell\n";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
    assert_eq!(decode_base64_lenient(" aGVsbG8=").as_deref(), Some(b"hello".as_slice()));
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
    assert_eq!(decode_base64_lenient("!!!"), None);
}

#[test]
fn extract_checkpoint_id_prefers_daemon() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"daemon":{"ckpt_id":"ckpt-daemon"},"ckpt_id":"ckpt-top"}"#)
            .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-daemon"));
}

#[test]
fn extract_checkpoint_id_falls_back_to_top_level_aliases() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id":"ckpt-alias"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-alias"));
}

#[test]
fn extract_checkpoint_id_missing_returns_none() {
    let v: serde_json::Value = serde_json::from_str(r#"{"nothing":1}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v), None);
}

#[test]
fn map_status_error_maps_taxonomy() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(401).expect("status"), "x", "op"),
        Error::Denied(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(403).expect("status"), "x", "op"),
        Error::Denied(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(404).expect("status"), "x", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(409).expect("status"), "x", "op"),
        Error::Invalid(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(429).expect("status"), "x", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(503).expect("status"), "x", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(500).expect("status"), "x", "op"),
        Error::Http { .. }
    ));
}

#[test]
fn is_timeout_exit_covers_timeout_codes() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// Error tests
// ---------------------------------------------------------------------------

#[test]
fn error_kind_classification_and_display() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(Error::Unsupported("x".into()).kind(), ErrorKind::Unsupported);
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

#[test]
fn error_from_conversions() {
    let e: Error = serde_json::from_str::<serde_json::Value>("{").unwrap_err().into();
    assert!(matches!(e, Error::Decode { .. }));
}

// ---------------------------------------------------------------------------
// Engine offline tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn engine_tracks_registered_names_offline() {
    let engine = engine();
    engine.register_sandbox("test-a", "sbx-a".to_string()).await;
    engine.register_sandbox("test-b", "sbx-b".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(
        engine.tracked_sandbox_names().await,
        vec!["test-a".to_string(), "test-b".to_string()]
    );
}

#[tokio::test]
async fn engine_resolve_falls_back_to_raw_name() {
    let engine = engine();
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
    engine.register_sandbox("known", "sbx-9".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("known").await, "sbx-9");
}

#[tokio::test]
async fn engine_unregister_takes_id() {
    let engine = engine();
    engine.register_sandbox("t", "sbx-1".to_string()).await;
    assert_eq!(engine.unregister_take_sandbox("t").await.as_deref(), Some("sbx-1"));
    assert_eq!(engine.unregister_take_sandbox("t").await, None);
}

#[tokio::test]
async fn engine_clone_for_parallel_has_isolated_registry() {
    let engine = engine();
    engine.register_sandbox("main", "sbx-1".to_string()).await;
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("branch", "sbx-2".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(clone.tracked_sandbox_count().await, 1);
}

// ---------------------------------------------------------------------------
// Plugin offline validation tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn plugin_fork_validation_rejects_bad_inputs() {
    let plugin = plugin();
    assert!(matches!(
        plugin.fork("ckpt", " ", 2, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        plugin.fork("", "test", 2, 2048).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn plugin_create_validation_rejects_bad_inputs() {
    let plugin = plugin();
    assert!(matches!(
        plugin.create(" ", "coding-agent", 2, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        plugin.create("test", "", 2, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        plugin.create("test", "coding-agent", 0, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        plugin.create("test", "coding-agent", 2, 0).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn plugin_upload_download_reject_blank_paths() {
    let plugin = plugin();
    assert!(matches!(
        plugin.upload("test", "  ", b"data").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        plugin.download("test", "").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn plugin_checkpoint_memory_is_tracked_and_cleared_on_destroy() {
    let plugin = plugin();
    assert_eq!(plugin.last_checkpoint_id("test").await, None);
    plugin
        .engine()
        .register_sandbox("test-registered", "sbx-1".to_string())
        .await;
    assert_eq!(
        plugin.engine().resolve_sandbox_id("test-registered").await,
        "sbx-1"
    );
    assert!(plugin.last_checkpoint_id("test-registered").await.is_none());
}

#[tokio::test]
async fn plugin_teardown_all_empty_is_ok() {
    let plugin = plugin();
    assert!(plugin.teardown_all().await.is_ok());
}