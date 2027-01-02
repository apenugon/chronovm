use herdr_chronovm_provider::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, ChronoVmEngine, ChronoVmHerdrProvider, CreateSandboxRequest,
    DaemonExec, Error, ErrorKind, ExecOutcome, ExecResponse, HandoffBundle, HerdrRemoteProvider,
    PaneSnapshot, PaneStatus, RemoteMachineSpec, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR,
    EXIT_SENTINEL_PREFIX,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn provider() -> ChronoVmHerdrProvider {
    ChronoVmHerdrProvider::from_api_key("k").expect("provider")
}

fn sample_snapshot() -> PaneSnapshot {
    PaneSnapshot {
        pane_name: "pane".to_string(),
        sandbox_id: "sbx-1".to_string(),
        ckpt_id: "ckpt-1".to_string(),
        status: PaneStatus::Idle,
    }
}

#[test]
fn pane_status_serialization_is_lowercase() {
    let v = serde_json::to_string(&PaneStatus::Working).expect("json");
    assert_eq!(v, "\"working\"");
    let parsed: PaneStatus = serde_json::from_str("\"hibernated\"").expect("parse");
    assert_eq!(parsed, PaneStatus::Hibernated);
}

#[test]
fn pane_status_helpers_match_contract() {
    assert!(PaneStatus::Working.can_hibernate());
    assert!(PaneStatus::Blocked.can_hibernate());
    assert!(PaneStatus::Idle.can_hibernate());
    assert!(!PaneStatus::Hibernated.can_hibernate());
    assert!(!PaneStatus::Stopped.can_hibernate());
    assert!(PaneStatus::Hibernated.can_resume());
    assert!(!PaneStatus::Working.can_resume());
    assert!(PaneStatus::Hibernated.is_active());
    assert!(!PaneStatus::Stopped.is_active());
}

#[test]
fn pane_status_as_str_covers_all_variants() {
    assert_eq!(PaneStatus::Working.as_str(), "working");
    assert_eq!(PaneStatus::Blocked.as_str(), "blocked");
    assert_eq!(PaneStatus::Idle.as_str(), "idle");
    assert_eq!(PaneStatus::Hibernated.as_str(), "hibernated");
    assert_eq!(PaneStatus::Stopped.as_str(), "stopped");
}

#[test]
fn remote_machine_spec_new_uses_defaults() {
    let spec = RemoteMachineSpec::new("agent-pane");
    assert_eq!(spec.name, "agent-pane");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(spec.workspace_dir, DEFAULT_WORKSPACE_DIR);
}

#[test]
fn remote_machine_spec_validation_success() {
    let spec = RemoteMachineSpec::new("pane");
    assert!(spec.validate().is_ok());
}

#[test]
fn remote_machine_spec_rejects_empty_name() {
    let spec = RemoteMachineSpec {
        name: "   ".to_string(),
        ..RemoteMachineSpec::new("pane")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn remote_machine_spec_rejects_empty_template() {
    let spec = RemoteMachineSpec {
        template: String::new(),
        ..RemoteMachineSpec::new("pane")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn remote_machine_spec_rejects_zero_vcpus() {
    let spec = RemoteMachineSpec {
        vcpus: 0,
        ..RemoteMachineSpec::new("pane")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn remote_machine_spec_rejects_zero_mem() {
    let spec = RemoteMachineSpec {
        mem_mib: 0,
        ..RemoteMachineSpec::new("pane")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn remote_machine_spec_rejects_relative_workspace() {
    let spec = RemoteMachineSpec {
        workspace_dir: "workspace".to_string(),
        ..RemoteMachineSpec::new("pane")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn remote_machine_spec_serde_roundtrip() {
    let spec = RemoteMachineSpec::new("pane");
    let json = serde_json::to_string(&spec).expect("json");
    let parsed: RemoteMachineSpec = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, spec);
}

#[test]
fn pane_snapshot_serde_roundtrip() {
    let snap = sample_snapshot();
    let json = serde_json::to_string(&snap).expect("json");
    let parsed: PaneSnapshot = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, snap);
}

#[test]
fn handoff_bundle_serde_roundtrip() {
    let bundle = HandoffBundle {
        from_pane: "a".to_string(),
        to_pane: "b".to_string(),
        ckpt_id: "ckpt".to_string(),
        sandbox_id: "sbx".to_string(),
        note: Some("hello".to_string()),
    };
    let json = serde_json::to_string(&bundle).expect("json");
    let parsed: HandoffBundle = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, bundle);
}

#[test]
fn config_normalizes_base_url() {
    assert_eq!(cfg().base_url, "https://example.com");
}

#[test]
fn config_builders_override_defaults() {
    let cfg = ChronoVmConfig::new(DEFAULT_BASE_URL, "k")
        .with_template("desktop-agent")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/work");
    assert_eq!(cfg.template, "desktop-agent");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workspace_dir, "/work");
}

#[test]
fn config_from_lookup_filters_empty_values() {
    assert_eq!(ChronoVmConfig::from_lookup("HERDR_TEST_MISSING_KEY"), None);
}

#[test]
fn config_from_env_requires_api_key() {
    std::env::remove_var("CHRONOVM_API_KEY");
    assert!(matches!(
        ChronoVmConfig::from_env(),
        Err(Error::MissingApiKey)
    ));
}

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
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("it's"), "'it'\\''s'");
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
fn build_wrapped_command_uses_herdr_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains(r#"printf '\n__HERDR_CVM_EXIT__:%s\n' "$__rc""#));
}

#[test]
fn build_file_scripts_quote_paths() {
    let write = build_write_file_script("/tmp/a b", "aGVsbG8=");
    assert!(write.contains("mkdir -p \"$(dirname '/tmp/a b')\""));
    assert!(write.contains("base64 -d > '/tmp/a b'"));
    assert_eq!(build_read_file_script("/tmp/a b"), "base64 '/tmp/a b'");
    assert_eq!(build_mkdir_script("/tmp/a b"), "mkdir -p '/tmp/a b'");
}

#[test]
fn extract_exit_code_prefers_herdr_sentinel_and_strips_lines() {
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
    let (clean, code) = extract_exit_code("ok\n__HERDR_CVM_EXIT__:nope");
    assert_eq!(code, 0);
    assert_eq!(clean, "ok\n");
}

#[test]
fn base64_roundtrip_and_lenient_decode() {
    let bytes = b"hello herdr\n";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
    assert_eq!(decode_base64_lenient(" aGVsbG8=").as_deref(), Some(b"hello".as_slice()));
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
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
fn exec_response_into_outcome_uses_sentinel() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"daemon":{"clean_stdout":"hello\n__HERDR_CVM_EXIT__:12\n","stderr":"warn"}}"#,
    )
    .expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 12);
    assert_eq!(out.stdout, "hello\n");
    assert_eq!(out.stderr, "warn");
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
fn extract_checkpoint_id_prefers_daemon() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"daemon":{"ckpt_id":"ckpt-daemon"},"ckpt_id":"ckpt-top"}"#)
            .expect("json");
    assert_eq!(
        extract_checkpoint_id(&v).as_deref(),
        Some("ckpt-daemon")
    );
}

#[test]
fn extract_checkpoint_id_falls_back_to_top_level_aliases() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id":"ckpt-alias"}"#).expect("json");
    assert_eq!(
        extract_checkpoint_id(&v).as_deref(),
        Some("ckpt-alias")
    );
}

#[test]
fn map_status_error_maps_taxonomy() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(401).expect("status"), "x", "op"),
        Error::Denied(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(404).expect("status"), "x", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(429).expect("status"), "x", "op"),
        Error::Unavailable(_)
    ));
}

#[test]
fn is_timeout_exit_covers_timeout_codes() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

#[test]
fn error_kind_classification_and_display() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

#[tokio::test]
async fn engine_tracks_registered_created_and_forked_names_offline() {
    let engine = engine();
    engine.register_sandbox("pane-a", "sbx-a".to_string()).await;
    engine.register_sandbox("pane-b", "sbx-b".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(
        engine.tracked_sandbox_names().await,
        vec!["pane-a".to_string(), "pane-b".to_string()]
    );
}

#[tokio::test]
async fn provider_offline_state_transitions() {
    let provider = provider();
    provider
        .engine()
        .register_sandbox("pane", "sbx-pane".to_string())
        .await;
    provider
        .engine()
        .register_sandbox("copy", "sbx-copy".to_string())
        .await;

    provider
        .engine()
        .register_sandbox("sbx-idle", "sbx-idle".to_string())
        .await;
    provider
        .put_pane_record_for_test(
            "pane",
            herdr_chronovm_provider::PaneRecordForTest {
                status: PaneStatus::Idle,
                sandbox_id: "sbx-pane".to_string(),
                last_ckpt_id: Some("ckpt".to_string()),
            },
        )
        .await;
    provider
        .engine()
        .register_sandbox("sbx-idle", "sbx-idle".to_string())
        .await;
    provider
        .put_pane_record_for_test(
            "copy",
            herdr_chronovm_provider::PaneRecordForTest {
                status: PaneStatus::Stopped,
                sandbox_id: "sbx-copy".to_string(),
                last_ckpt_id: None,
            },
        )
        .await;

    assert_eq!(provider.pane_status("pane").await.expect("status"), PaneStatus::Idle);
    assert_eq!(provider.pane_status("copy").await.expect("status"), PaneStatus::Stopped);
    assert_eq!(provider.pane_status("missing").await.expect("status"), PaneStatus::Stopped);
}

#[tokio::test]
async fn provider_fork_validation_errors_offline() {
    let provider = provider();
    assert!(matches!(
        provider.fork_pane("ckpt", " ", 2, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        provider.fork_pane("ckpt", "pane", 0, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        provider.fork_pane("ckpt", "pane", 2, 0).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn provider_hibernate_resume_state_validation_offline() {
    let provider = provider();
    provider
        .engine()
        .register_sandbox("sbx-idle", "sbx-idle".to_string())
        .await;
    provider
        .put_pane_record_for_test(
            "stopped",
            herdr_chronovm_provider::PaneRecordForTest {
                status: PaneStatus::Stopped,
                sandbox_id: "sbx-stopped".to_string(),
                last_ckpt_id: None,
            },
        )
        .await;
    assert!(matches!(
        provider.hibernate_idle_pane("stopped").await,
        Err(Error::State(_))
    ));

    provider
        .engine()
        .register_sandbox("sbx-idle", "sbx-idle".to_string())
        .await;
    provider
        .put_pane_record_for_test(
            "idle",
            herdr_chronovm_provider::PaneRecordForTest {
                status: PaneStatus::Idle,
                sandbox_id: "sbx-idle".to_string(),
                last_ckpt_id: None,
            },
        )
        .await;
    assert_eq!(provider.pane_status("idle").await.expect("status"), PaneStatus::Idle);
    assert!(provider.engine().tracked_sandbox_names().await.contains(&"sbx-idle".to_string()));
}