use zellij_chronovm_pane::{
    build_command_with_timeout, build_env_prefix, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, ChronoVmEngine, ChronoVmPaneProvider, ChronoVmZellijManager,
    CreateSandboxRequest, DaemonExec, Error, ErrorKind, ExecOutcome, ExecResponse, PaneHandle,
    PaneRunReceipt, PaneSpec, PaneSplitPlan, PaneState, API_KEY_ENV, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn manager() -> ChronoVmZellijManager {
    ChronoVmZellijManager::new(engine())
}

fn sample_spec() -> PaneSpec {
    PaneSpec::new("pane-1")
        .with_tab_name("main")
        .with_template(DEFAULT_TEMPLATE)
        .with_cwd("/workspace")
        .with_env("CI", "1")
        .with_vcpus(2)
        .with_mem_mib(2048)
}

fn sample_receipt() -> PaneRunReceipt {
    PaneRunReceipt {
        pane_id: "pane-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 0,
        stdout: "hello\n".to_string(),
        stderr: String::new(),
    }
}

// PaneState tests

#[test]
fn pane_state_as_str_covers_all_variants() {
    assert_eq!(PaneState::Active.as_str(), "active");
    assert_eq!(PaneState::Frozen.as_str(), "frozen");
    assert_eq!(PaneState::Closed.as_str(), "closed");
}

#[test]
fn pane_state_is_runnable_only_when_active() {
    assert!(PaneState::Active.is_runnable());
    assert!(!PaneState::Frozen.is_runnable());
    assert!(!PaneState::Closed.is_runnable());
}

#[test]
fn pane_state_can_wake_only_from_frozen() {
    assert!(PaneState::Frozen.can_wake());
    assert!(!PaneState::Active.can_wake());
    assert!(!PaneState::Closed.can_wake());
}

#[test]
fn pane_state_can_close_from_active_and_frozen() {
    assert!(PaneState::Active.can_close());
    assert!(PaneState::Frozen.can_close());
    assert!(!PaneState::Closed.can_close());
}

#[test]
fn pane_state_allowed_transitions() {
    assert!(PaneState::Active.transition_to(PaneState::Frozen).is_ok());
    assert!(PaneState::Frozen.transition_to(PaneState::Active).is_ok());
    assert!(PaneState::Active.transition_to(PaneState::Closed).is_ok());
    assert!(PaneState::Frozen.transition_to(PaneState::Closed).is_ok());
}

#[test]
fn pane_state_rejected_transitions() {
    assert!(matches!(
        PaneState::Closed.transition_to(PaneState::Active),
        Err(Error::State(_))
    ));
    assert!(matches!(
        PaneState::Active.transition_to(PaneState::Active),
        Err(Error::State(_))
    ));
    assert!(matches!(
        PaneState::Frozen.transition_to(PaneState::Frozen),
        Err(Error::State(_))
    ));
    assert!(matches!(
        PaneState::Closed.transition_to(PaneState::Frozen),
        Err(Error::State(_))
    ));
}

#[test]
fn pane_state_serde_roundtrip() {
    let state = PaneState::Frozen;
    let json = serde_json::to_string(&state).expect("json");
    assert_eq!(json, "\"frozen\"");
    let parsed: PaneState = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, state);
}

// PaneSpec tests

#[test]
fn pane_spec_new_uses_defaults() {
    let spec = PaneSpec::new("pane-x");
    assert_eq!(spec.pane_id, "pane-x");
    assert_eq!(spec.tab_name, "chronovm");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.cwd.is_none());
    assert!(spec.env.is_empty());
}

#[test]
fn pane_spec_builders_apply_all_fields() {
    let spec = sample_spec();
    assert_eq!(spec.pane_id, "pane-1");
    assert_eq!(spec.tab_name, "main");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.cwd.as_deref(), Some("/workspace"));
    assert_eq!(spec.env, vec![("CI".to_string(), "1".to_string())]);
    assert_eq!(spec.vcpus, 2);
    assert_eq!(spec.mem_mib, 2048);
}

#[test]
fn pane_spec_validation_success() {
    assert!(sample_spec().validate().is_ok());
}

#[test]
fn pane_spec_rejects_empty_pane_id() {
    let spec = PaneSpec {
        pane_id: "   ".to_string(),
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn pane_spec_rejects_empty_template() {
    let spec = PaneSpec {
        template: String::new(),
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn pane_spec_rejects_zero_vcpus() {
    let spec = PaneSpec {
        vcpus: 0,
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn pane_spec_rejects_zero_mem() {
    let spec = PaneSpec {
        mem_mib: 0,
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn pane_spec_command_prelude_with_cwd_and_env() {
    let prelude = sample_spec().command_prelude();
    assert!(prelude.contains("export 'CI'='1'"));
    assert!(prelude.contains("cd '/workspace' && "));
    assert!(prelude.starts_with("export"));
    assert!(prelude.ends_with("&& "));
}

#[test]
fn pane_spec_command_prelude_env_only() {
    let spec = PaneSpec::new("p").with_env("A", "b");
    let prelude = spec.command_prelude();
    assert!(prelude.contains("export 'A'='b'"));
    assert!(!prelude.contains("cd "));
}

#[test]
fn pane_spec_command_prelude_cwd_only() {
    let spec = PaneSpec::new("p").with_cwd("/tmp");
    assert_eq!(spec.command_prelude(), "cd '/tmp' && ");
}

#[test]
fn pane_spec_command_prelude_empty_when_bare() {
    let spec = PaneSpec::new("p");
    assert_eq!(spec.command_prelude(), "");
}

#[test]
fn pane_spec_command_prelude_ignores_blank_cwd() {
    let spec = PaneSpec::new("p").with_cwd("   ");
    assert_eq!(spec.command_prelude(), "");
}

#[test]
fn pane_spec_serde_roundtrip() {
    let spec = sample_spec();
    let json = serde_json::to_string(&spec).expect("json");
    let parsed: PaneSpec = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, spec);
}

// PaneHandle tests

#[test]
fn pane_handle_active_is_runnable() {
    let handle = PaneHandle::active("p", "tab", "sbx");
    assert_eq!(handle.state, PaneState::Active);
    assert!(handle.is_runnable());
}

#[test]
fn pane_handle_frozen_is_not_runnable() {
    let mut handle = PaneHandle::active("p", "tab", "sbx");
    handle.state = PaneState::Frozen;
    assert!(!handle.is_runnable());
}

#[test]
fn pane_handle_serde_roundtrip() {
    let handle = PaneHandle::active("p", "tab", "sbx");
    let json = serde_json::to_string(&handle).expect("json");
    let parsed: PaneHandle = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, handle);
}

// PaneRunReceipt tests

#[test]
fn pane_run_receipt_success_helper() {
    assert!(sample_receipt().is_success());
    let mut failed = sample_receipt();
    failed.exit_code = 1;
    assert!(!failed.is_success());
}

#[test]
fn pane_run_receipt_serde_roundtrip() {
    let receipt = sample_receipt();
    let json = serde_json::to_string(&receipt).expect("json");
    let parsed: PaneRunReceipt = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, receipt);
}

// PaneSplitPlan tests

#[test]
fn split_plan_new_validates_and_counts() {
    let plan = PaneSplitPlan::new(
        "src",
        vec!["a".to_string(), "b".to_string()],
        2,
        2048,
    )
    .expect("plan");
    assert_eq!(plan.fork_count(), 2);
}

#[test]
fn split_plan_rejects_empty_source() {
    assert!(matches!(
        PaneSplitPlan::new("  ", vec!["a".to_string()], 2, 2048),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn split_plan_rejects_no_forks() {
    assert!(matches!(
        PaneSplitPlan::new("src", vec![], 2, 2048),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn split_plan_rejects_blank_fork_name() {
    assert!(matches!(
        PaneSplitPlan::new("src", vec!["".to_string()], 2, 2048),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn split_plan_rejects_duplicate_fork_names() {
    assert!(matches!(
        PaneSplitPlan::new(
            "src",
            vec!["dup".to_string(), " dup ".to_string()],
            2,
            2048
        ),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn split_plan_rejects_zero_resources() {
    assert!(PaneSplitPlan::new("src", vec!["a".to_string()], 0, 2048).is_err());
    assert!(PaneSplitPlan::new("src", vec!["a".to_string()], 2, 0).is_err());
}

#[test]
fn split_plan_serde_roundtrip() {
    let plan = PaneSplitPlan::new(
        "src",
        vec!["a".to_string(), "b".to_string()],
        2,
        2048,
    )
    .expect("plan");
    let json = serde_json::to_string(&plan).expect("json");
    let parsed: PaneSplitPlan = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, plan);
}

// Client helper tests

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
fn build_env_prefix_quotes_and_joins() {
    let env = vec![
        ("A".to_string(), "1".to_string()),
        ("B".to_string(), "it's".to_string()),
    ];
    let prefix = build_env_prefix(&env);
    assert!(prefix.starts_with("export 'A'='1' && export 'B'='it'\\''s' && "));
}

#[test]
fn build_env_prefix_skips_blank_keys_and_empty_input() {
    assert_eq!(build_env_prefix(&[]), "");
    let env = vec![
        ("  ".to_string(), "x".to_string()),
        ("".to_string(), "y".to_string()),
    ];
    assert_eq!(build_env_prefix(&env), "");
}

#[test]
fn build_wrapped_command_uses_zellij_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains(r#"printf '\n__ZELLIJ_CVM_EXIT__:%s\n' "$__rc""#));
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
fn extract_exit_code_prefers_zellij_sentinel_and_strips_lines() {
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
    let (clean, code) = extract_exit_code("ok\n__ZELLIJ_CVM_EXIT__:nope");
    assert_eq!(code, 0);
    assert_eq!(clean, "ok\n");
}

#[test]
fn base64_roundtrip_and_lenient_decode() {
    let bytes = b"hello zellij\n";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
    assert_eq!(decode_base64_lenient(" aGVsbG8=").as_deref(), Some(b"hello".as_slice()));
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
    assert!(decode_base64_lenient("!!!!").is_none());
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
        r#"{"daemon":{"clean_stdout":"hello\n__ZELLIJ_CVM_EXIT__:12\n","stderr":"warn"}}"#,
    )
    .expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 12);
    assert_eq!(out.stdout, "hello\n");
    assert_eq!(out.stderr, "warn");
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
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-daemon"));
}

#[test]
fn extract_checkpoint_id_falls_back_to_top_level_aliases() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id":"ckpt-alias"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-alias"));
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
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(409).expect("status"), "x", "op"),
        Error::Invalid(_)
    ));
}

#[test]
fn is_timeout_exit_covers_timeout_codes() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// Config tests

#[test]
fn config_normalizes_base_url() {
    assert_eq!(cfg().base_url, "https://example.com");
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
fn config_from_lookup_filters_empty_values() {
    assert_eq!(ChronoVmConfig::from_lookup("ZELLIJ_TEST_MISSING_KEY"), None);
}

#[test]
fn config_from_env_requires_api_key() {
    std::env::remove_var(API_KEY_ENV);
    assert!(matches!(
        ChronoVmConfig::from_env(),
        Err(Error::MissingApiKey)
    ));
}

// Error tests

#[test]
fn error_kind_classification_and_display() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

#[test]
fn error_display_messages() {
    let err = Error::State("pane closed".to_string());
    assert_eq!(err.to_string(), "state transition rejected: pane closed");
    let err = Error::Process("boom".to_string());
    assert_eq!(err.to_string(), "process failed: boom");
}

// Manager offline tests

#[tokio::test]
async fn manager_compose_command_prefixes_prelude() {
    let spec = sample_spec();
    let cmd = ChronoVmZellijManager::compose_command(&spec, "make test");
    assert!(cmd.contains("export 'CI'='1'"));
    assert!(cmd.contains("cd '/workspace' && "));
    assert!(cmd.ends_with("make test"));
}

#[tokio::test]
async fn manager_build_receipt_carries_fields() {
    let out = ExecOutcome {
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    let receipt = ChronoVmZellijManager::build_receipt("pane-1", "sbx-1", out);
    assert_eq!(receipt.pane_id, "pane-1");
    assert_eq!(receipt.sandbox_id, "sbx-1");
    assert!(receipt.is_success());
}

#[tokio::test]
async fn manager_rejects_blank_open_pane_spec() {
    let mgr = manager();
    let spec = PaneSpec {
        pane_id: "  ".to_string(),
        ..sample_spec()
    };
    assert!(matches!(
        ChronoVmPaneProvider::open_pane(&mgr, &spec).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn manager_rejects_blank_run_command() {
    let mgr = manager();
    assert!(matches!(
        ChronoVmPaneProvider::run_in_pane(&mgr, "pane-1", "   ", None).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn manager_rejects_blank_sync_and_read_paths() {
    let mgr = manager();
    assert!(matches!(
        ChronoVmPaneProvider::sync_file_to_pane(&mgr, "pane-1", "", b"x").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        ChronoVmPaneProvider::read_file_from_pane(&mgr, "pane-1", "  ").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn manager_rejects_invalid_split_plan_offline() {
    let mgr = manager();
    let plan = PaneSplitPlan {
        source_pane_id: "src".to_string(),
        fork_names: vec![],
        vcpus: 2,
        mem_mib: 2048,
    };
    assert!(matches!(
        ChronoVmPaneProvider::split_pane_cow(&mgr, &plan).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn manager_tracks_registered_panes_offline() {
    let mgr = manager();
    mgr.engine().register_sandbox("pane-a", "sbx-a".to_string()).await;
    mgr.engine().register_sandbox("pane-b", "sbx-b".to_string()).await;
    assert_eq!(mgr.open_pane_count().await, 2);
    assert_eq!(
        mgr.open_pane_ids().await,
        vec!["pane-a".to_string(), "pane-b".to_string()]
    );
    mgr.engine()
        .register_sandbox("pane-a", "sbx-a".to_string())
        .await;
    assert_eq!(mgr.open_pane_count().await, 2);
}

#[tokio::test]
async fn manager_resolve_unknown_pane_falls_through_to_name() {
    let mgr = manager();
    assert_eq!(mgr.engine().resolve_sandbox_id("ghost").await, "ghost");
}

#[tokio::test]
async fn manager_close_unknown_pane_is_idempotent_offline() {
    let mgr = manager();
    assert!(ChronoVmPaneProvider::close_pane(&mgr, "never-opened").await.is_ok());
}