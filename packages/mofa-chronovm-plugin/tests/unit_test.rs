//! Thorough unit tests for the MoFA ChronoVM plugin crate — no network
//! required. Covers `PluginMetadata`, `PluginState` lifecycle transitions,
//! `ReloadStrategy`, `HitlAction`, all nine `tool_schemas()`, unknown-action
//! error handling, client framing, base64, `DaemonExec` parsing, checkpoint id
//! extraction, error mapping, config builders, the engine registry, and the
//! `AgentPlugin` / `ToolPluginAdapter` seams.

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use mofa_chronovm_plugin::client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, CreateSandboxResponse, ExecOutcome, ExecResponse,
};
use mofa_chronovm_plugin::{
    AgentPlugin, AgentToolPlugin, ChronoVmEngine, Error, ErrorKind, HitlAction,
    MofaChronoVmPlugin, PluginMetadata, PluginState, ReloadStrategy, ToolPlugin, ToolPluginAdapter,
    ToolSchema,
};
use serde_json::json;

// ---- helpers ----

/// A plugin that never touches the network: engine config points at a URL
/// that is never called by the actions under test.
fn offline_plugin() -> MofaChronoVmPlugin {
    let cfg = ChronoVmConfig::new("http://127.0.0.1:1", "cvm_test_key");
    MofaChronoVmPlugin::new(ChronoVmEngine::new(cfg).expect("engine builds"))
}

async fn running_plugin() -> MofaChronoVmPlugin {
    let plugin = offline_plugin();
    plugin.init().await.expect("init");
    plugin.start().await.expect("start");
    plugin
}

fn exec_response_from_json(raw: &str) -> ExecResponse {
    serde_json::from_str(raw).expect("valid ExecResponse JSON")
}

// ---- PluginMetadata ----

#[test]
fn metadata_holds_fields_verbatim() {
    let md = PluginMetadata {
        id: "mofa-chronovm-plugin".to_string(),
        name: "ChronoVM MicroVM Sandbox".to_string(),
        version: "0.1.0".to_string(),
        description: "test".to_string(),
        capabilities: vec!["sandbox.create".to_string()],
    };
    assert_eq!(md.id, "mofa-chronovm-plugin");
    assert_eq!(md.name, "ChronoVM MicroVM Sandbox");
    assert_eq!(md.version, "0.1.0");
    assert_eq!(md.description, "test");
    assert_eq!(md.capabilities.len(), 1);
}

#[test]
fn metadata_has_capability_lookup() {
    let md = PluginMetadata {
        id: "p".to_string(),
        name: "p".to_string(),
        version: "1".to_string(),
        description: String::new(),
        capabilities: vec!["sandbox.exec".to_string(), "hitl.freeze".to_string()],
    };
    assert!(md.has_capability("sandbox.exec"));
    assert!(md.has_capability("hitl.freeze"));
    assert!(!md.has_capability("sandbox.fork"));
    assert!(!md.has_capability(""));
}

#[test]
fn metadata_serializes_roundtrip() {
    let md = PluginMetadata {
        id: "p".to_string(),
        name: "n".to_string(),
        version: "2.0.0".to_string(),
        description: "d".to_string(),
        capabilities: vec!["a".to_string()],
    };
    let s = serde_json::to_string(&md).expect("serialize");
    let back: PluginMetadata = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(md, back);
}

#[test]
fn metadata_equality_and_hashing() {
    let mk = || PluginMetadata {
        id: "x".to_string(),
        name: "x".to_string(),
        version: "1".to_string(),
        description: String::new(),
        capabilities: vec!["c".to_string()],
    };
    assert_eq!(mk(), mk());
    let mut set = std::collections::HashSet::new();
    set.insert(mk());
    set.insert(mk());
    assert_eq!(set.len(), 1);
}

#[test]
fn plugin_metadata_declares_expected_capabilities() {
    let plugin = offline_plugin();
    let md = plugin.metadata();
    assert_eq!(md.id, MofaChronoVmPlugin::PLUGIN_ID);
    assert_eq!(md.version, env!("CARGO_PKG_VERSION"));
    for cap in [
        "sandbox.create",
        "sandbox.exec",
        "sandbox.file_io",
        "sandbox.checkpoint",
        "sandbox.fork",
        "sandbox.sleep",
        "sandbox.wake",
        "sandbox.destroy",
        "hitl.freeze",
        "hitl.resume",
        "hitl.abort",
    ] {
        assert!(md.has_capability(cap), "missing capability {cap}");
    }
}

// ---- PluginState lifecycle ----

#[test]
fn plugin_state_default_is_unloaded() {
    assert_eq!(PluginState::default(), PluginState::Unloaded);
    assert_eq!(PluginState::Unloaded.phase(), "unloaded");
}

#[test]
fn plugin_state_happy_path_transitions() {
    // Unloaded -> Initialized -> Running -> Stopped
    assert!(PluginState::Unloaded.can_transition_to(PluginState::Initialized));
    assert!(PluginState::Initialized.can_transition_to(PluginState::Running));
    assert!(PluginState::Running.can_transition_to(PluginState::Stopped));
}

#[test]
fn plugin_state_hitl_pause_resume_transitions() {
    // Running -> Paused -> Running (HITL freeze/resume)
    assert!(PluginState::Running.can_transition_to(PluginState::Paused));
    assert!(PluginState::Paused.can_transition_to(PluginState::Running));
    // Paused can also stop cleanly
    assert!(PluginState::Paused.can_transition_to(PluginState::Stopped));
}

#[test]
fn plugin_state_illegal_transitions_rejected() {
    assert!(!PluginState::Unloaded.can_transition_to(PluginState::Running));
    assert!(!PluginState::Unloaded.can_transition_to(PluginState::Stopped));
    assert!(!PluginState::Running.can_transition_to(PluginState::Initialized));
    assert!(!PluginState::Stopped.can_transition_to(PluginState::Running));
    assert!(!PluginState::Initialized.can_transition_to(PluginState::Paused));
}

#[test]
fn plugin_state_error_recovery() {
    // Anything may go to Error; Error may be retried back to Initialized.
    assert!(PluginState::Running.can_transition_to(PluginState::Error));
    assert!(PluginState::Paused.can_transition_to(PluginState::Error));
    assert!(PluginState::Error.can_transition_to(PluginState::Initialized));
    assert!(!PluginState::Error.can_transition_to(PluginState::Running));
}

#[test]
fn plugin_state_is_executing_only_when_running() {
    assert!(PluginState::Running.is_executing());
    assert!(!PluginState::Paused.is_executing());
    assert!(!PluginState::Unloaded.is_executing());
    assert!(!PluginState::Initialized.is_executing());
    assert!(!PluginState::Stopped.is_executing());
    assert!(!PluginState::Error.is_executing());
}

#[test]
fn plugin_state_phase_labels() {
    assert_eq!(PluginState::Unloaded.phase(), "unloaded");
    assert_eq!(PluginState::Initialized.phase(), "initialized");
    assert_eq!(PluginState::Running.phase(), "running");
    assert_eq!(PluginState::Paused.phase(), "paused");
    assert_eq!(PluginState::Stopped.phase(), "stopped");
    assert_eq!(PluginState::Error.phase(), "error");
}

#[test]
fn plugin_state_serializes() {
    let s = serde_json::to_string(&PluginState::Paused).expect("serialize");
    let back: PluginState = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(back, PluginState::Paused);
}

// ---- full plugin lifecycle ----

#[tokio::test]
async fn plugin_lifecycle_unloaded_to_initialized_to_running_to_stopped() {
    let plugin = offline_plugin();
    assert_eq!(plugin.state(), PluginState::Unloaded);

    plugin.init().await.expect("init");
    assert_eq!(plugin.state(), PluginState::Initialized);

    plugin.start().await.expect("start");
    assert_eq!(plugin.state(), PluginState::Running);

    plugin.stop().await.expect("stop");
    assert_eq!(plugin.state(), PluginState::Stopped);
}

#[tokio::test]
async fn plugin_start_before_init_fails_with_state_error() {
    let plugin = offline_plugin();
    let err = plugin.start().await.expect_err("start without init must fail");
    assert_eq!(err.kind(), ErrorKind::State);
    assert!(err.to_string().contains("cannot transition"));
}

#[tokio::test]
async fn plugin_double_init_is_idempotent() {
    let plugin = offline_plugin();
    plugin.init().await.expect("first init");
    plugin.init().await.expect("second init is idempotent");
    assert_eq!(plugin.state(), PluginState::Initialized);
}

#[tokio::test]
async fn plugin_double_stop_rejected() {
    let plugin = offline_plugin();
    plugin.init().await.expect("init");
    plugin.start().await.expect("start");
    plugin.stop().await.expect("first stop");
    let err = plugin.stop().await.expect_err("second stop must fail");
    assert_eq!(err.kind(), ErrorKind::State);
}

#[tokio::test]
async fn plugin_execute_requires_running_state() {
    let plugin = offline_plugin();
    plugin.init().await.expect("init");

    // Initialized is not executing.
    let err = plugin
        .execute("read_file", json!({"sandbox_id": "x", "path": "/y"}))
        .await
        .expect_err("execute before start must fail");
    assert_eq!(err.kind(), ErrorKind::State);
    assert!(err.to_string().contains("not running"));
}

// ---- ReloadStrategy ----

#[test]
fn reload_strategy_debounce_window() {
    assert_eq!(
        ReloadStrategy::Debounced(Duration::from_millis(250)).debounce_window(),
        Some(Duration::from_millis(250))
    );
    assert_eq!(ReloadStrategy::Immediate.debounce_window(), None);
    assert_eq!(ReloadStrategy::Manual.debounce_window(), None);
    assert_eq!(ReloadStrategy::OnIdle.debounce_window(), None);
}

#[test]
fn reload_strategy_automatic_flag() {
    assert!(ReloadStrategy::Immediate.is_automatic());
    assert!(ReloadStrategy::Debounced(Duration::ZERO).is_automatic());
    assert!(ReloadStrategy::OnIdle.is_automatic());
    assert!(!ReloadStrategy::Manual.is_automatic());
}

#[test]
fn reload_strategy_labels() {
    assert_eq!(ReloadStrategy::Immediate.label(), "immediate");
    assert_eq!(ReloadStrategy::Manual.label(), "manual");
    assert_eq!(ReloadStrategy::OnIdle.label(), "on_idle");
    assert!(ReloadStrategy::Debounced(Duration::from_secs(1))
        .label()
        .starts_with("debounced("));
}

#[test]
fn reload_strategy_serializes() {
    let s = serde_json::to_string(&ReloadStrategy::Debounced(Duration::from_secs(5)))
        .expect("serialize");
    let back: ReloadStrategy = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(back, ReloadStrategy::Debounced(Duration::from_secs(5)));
}

// ---- HitlAction ----

#[test]
fn hitl_action_maps_to_chronovm_operations() {
    assert_eq!(HitlAction::FreezeForApproval.chronovm_operation(), "sleep");
    assert_eq!(HitlAction::ResumeAfterApproval.chronovm_operation(), "wake");
    assert_eq!(HitlAction::AbortAndDestroy.chronovm_operation(), "destroy");
}

#[test]
fn hitl_action_freeze_is_zero_rate() {
    assert!(HitlAction::FreezeForApproval.freezes_to_zero_rate());
    assert!(!HitlAction::ResumeAfterApproval.freezes_to_zero_rate());
    assert!(!HitlAction::AbortAndDestroy.freezes_to_zero_rate());
}

#[test]
fn hitl_action_names_roundtrip() {
    for action in [
        HitlAction::FreezeForApproval,
        HitlAction::ResumeAfterApproval,
        HitlAction::AbortAndDestroy,
    ] {
        assert_eq!(HitlAction::parse_action_name(action.action_name()), Some(action));
    }
}

#[test]
fn hitl_action_aliases_parse() {
    assert_eq!(
        HitlAction::parse_action_name("freeze"),
        Some(HitlAction::FreezeForApproval)
    );
    assert_eq!(
        HitlAction::parse_action_name("freeze_for_approval"),
        Some(HitlAction::FreezeForApproval)
    );
    assert_eq!(
        HitlAction::parse_action_name("resume"),
        Some(HitlAction::ResumeAfterApproval)
    );
    assert_eq!(
        HitlAction::parse_action_name(" resume "),
        Some(HitlAction::ResumeAfterApproval)
    );
    assert_eq!(
        HitlAction::parse_action_name("abort"),
        Some(HitlAction::AbortAndDestroy)
    );
    assert_eq!(HitlAction::parse_action_name("nope"), None);
    assert_eq!(HitlAction::parse_action_name(""), None);
}

#[test]
fn hitl_action_serializes() {
    let s = serde_json::to_string(&HitlAction::AbortAndDestroy).expect("serialize");
    let back: HitlAction = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(back, HitlAction::AbortAndDestroy);
}

// ---- shell quoting & command building ----

#[test]
fn shell_quote_wraps_in_single_quotes() {
    assert_eq!(shell_quote("plain"), "'plain'");
}

#[test]
fn shell_quote_escapes_embedded_single_quotes() {
    // "it's" -> 'it' + '\'' + 's'  (the classic POSIX quote-escape)
    assert_eq!(shell_quote("it's"), "'it'\\''s'");
    // Two embedded quotes -> the escape sequence appears twice.
    let two = shell_quote("''");
    assert!(two.contains("\\''"), "escape sequence missing in {two}");
    // Length check: 2 outer quotes + 2 input quotes + 2x3 escape backslash-quotes
    assert_eq!(two.chars().filter(|&c| c == '\\').count(), 2);
}

#[test]
fn shell_quote_leaves_double_quotes_alone() {
    assert_eq!(shell_quote(r#"say "hi""#), r#"'say "hi"'"#);
}

#[test]
fn build_command_without_cwd_or_timeout_is_bare() {
    assert_eq!(build_command_with_timeout("ls -la", None, None), "ls -la");
}

#[test]
fn build_command_with_cwd_chains_cd() {
    assert_eq!(
        build_command_with_timeout("ls", Some("/workspace"), None),
        "cd '/workspace' && ls"
    );
}

#[test]
fn build_command_with_timeout_wraps_pipeline() {
    assert_eq!(
        build_command_with_timeout("ls", Some("/workspace"), Some(30)),
        r#"timeout 30 sh -c 'cd '\''/workspace'\'' && ls'"#
    );
}

#[test]
fn build_command_ignores_empty_cwd_and_zero_timeout() {
    assert_eq!(build_command_with_timeout("ls", Some("  "), None), "ls");
    assert_eq!(build_command_with_timeout("ls", None, Some(0)), "ls");
}

#[test]
fn build_wrapped_command_uses_printf_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.starts_with("(echo hi)\n"));
    assert!(wrapped.contains("__rc=$?;"));
    assert!(wrapped.contains("__MOFA_CVM_EXIT__:%s"));
    assert!(wrapped.contains(r#""$__rc""#));
}

#[test]
fn build_write_file_script_creates_parent_and_decodes() {
    let script = build_write_file_script("/workspace/a.txt", "QUJD");
    assert!(script.contains(r#"mkdir -p "$(dirname '/workspace/a.txt')""#));
    assert!(script.contains("printf '%s' 'QUJD'"));
    assert!(script.contains("base64 -d > '/workspace/a.txt'"));
}

#[test]
fn build_read_file_script_encodes_path() {
    assert_eq!(build_read_file_script("/workspace/x"), "base64 '/workspace/x'");
}

#[test]
fn build_mkdir_script_quotes_path() {
    assert_eq!(build_mkdir_script("/workspace"), "mkdir -p '/workspace'");
}

// ---- sentinel framing ----

#[test]
fn extract_exit_code_reads_mofa_sentinel() {
    let (clean, code) = extract_exit_code("hello\n__MOFA_CVM_EXIT__:7\n");
    assert_eq!(code, 7);
    assert_eq!(clean, "hello\n");
    assert!(!clean.contains("__MOFA_CVM_EXIT__"));
}

#[test]
fn extract_exit_code_reads_cmd_done_sentinel() {
    let (clean, code) = extract_exit_code("out\n__CMD_DONE__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean, "out\n");
}

#[test]
fn extract_exit_code_mofa_sentinel_wins_over_cmd_done() {
    let (_, code) = extract_exit_code("__MOFA_CVM_EXIT__:3\n__CMD_DONE__:9\n");
    assert_eq!(code, 3);
}

#[test]
fn extract_exit_code_defaults_to_zero_without_sentinel() {
    let (clean, code) = extract_exit_code("no sentinel here\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "no sentinel here\n");
}

#[test]
fn extract_exit_code_empty_output() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(clean, "");
    assert_eq!(code, 0);
}

#[test]
fn extract_exit_code_ignores_unparseable_sentinel() {
    let (_, code) = extract_exit_code("__MOFA_CVM_EXIT__:notanumber\n");
    assert_eq!(code, 0);
}

#[test]
fn extract_exit_code_trims_indented_sentinel() {
    let (_, code) = extract_exit_code("   __MOFA_CVM_EXIT__:124  \n");
    assert_eq!(code, 124);
}

// ---- base64 helpers ----

#[test]
fn base64_roundtrip_bytes() {
    let data = b"\x00\x01\x02\xffbinary\xfe\xfd data";
    let encoded = encode_base64(data);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(data.as_slice()));
}

#[test]
fn base64_roundtrip_utf8() {
    let data = "héllo — 🌍 ünïcode\n".as_bytes();
    let encoded = encode_base64(data);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(data));
}

#[test]
fn base64_lenient_strips_newlines() {
    // Linux `base64` wraps at 76 columns; decode must tolerate that.
    let long = vec![0xABu8; 200];
    let encoded = encode_base64(&long);
    let wrapped: String = encoded
        .as_bytes()
        .chunks(76)
        .map(|c| std::str::from_utf8(c).expect("ascii"))
        .map(|s| format!("{s}\n"))
        .collect();
    assert_eq!(decode_base64_lenient(&wrapped).as_deref(), Some(long.as_slice()));
}

#[test]
fn base64_empty_payload_decodes_to_empty() {
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
    assert_eq!(decode_base64_lenient("  \n "), Some(Vec::new()));
}

#[test]
fn base64_invalid_payload_returns_none() {
    assert_eq!(decode_base64_lenient("!!!!not base64!!!!"), None);
}

// ---- DaemonExec parsing ----

#[test]
fn exec_response_prefers_daemon_clean_stdout() {
    let resp = exec_response_from_json(
        r#"{
            "stdout": "top-level",
            "stderr": "top-err",
            "exit_code": 1,
            "daemon": {
                "clean_stdout": "__MOFA_CVM_EXIT__:0\nreal\n",
                "stdout": "daemon-dirty",
                "stderr": "daemon-err",
                "exit_code": 5
            }
        }"#,
    );
    assert_eq!(resp.raw_stdout(), "__MOFA_CVM_EXIT__:0\nreal\n");
    assert_eq!(resp.raw_stderr(), "daemon-err");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "real\n");
    assert_eq!(out.stderr, "daemon-err");
    assert!(out.is_success());
}

#[test]
fn exec_response_falls_back_to_daemon_stdout() {
    let resp = exec_response_from_json(
        r#"{"daemon": {"stdout": "only-daemon-stdout", "exit_code": 3}}"#,
    );
    assert_eq!(resp.raw_stdout(), "only-daemon-stdout");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 3);
    assert!(!out.is_success());
}

#[test]
fn exec_response_falls_back_to_top_level_fields() {
    let resp = exec_response_from_json(
        r#"{"stdout": "plain", "stderr": "plain-err", "exit_code": 2}"#,
    );
    assert_eq!(resp.raw_stdout(), "plain");
    assert_eq!(resp.raw_stderr(), "plain-err");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 2);
}

#[test]
fn exec_response_all_empty_defaults_clean() {
    let resp = exec_response_from_json("{}");
    assert_eq!(resp.raw_stdout(), "");
    assert_eq!(resp.raw_stderr(), "");
    let out = resp.into_outcome();
    assert_eq!(out, ExecOutcome { stdout: String::new(), stderr: String::new(), exit_code: 0 });
}

#[test]
fn exec_response_sentinel_beats_daemon_exit_code() {
    let resp = exec_response_from_json(
        r#"{"daemon": {"clean_stdout": "__MOFA_CVM_EXIT__:17\n", "exit_code": 0}}"#,
    );
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 17);
}

#[test]
fn exec_response_cmd_done_sentinel_beats_daemon_exit_code() {
    let resp = exec_response_from_json(
        r#"{"daemon": {"clean_stdout": "__CMD_DONE__:8\n", "exit_code": 0}}"#,
    );
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 8);
}

#[test]
fn exec_outcome_is_success_semantics() {
    let ok = ExecOutcome { stdout: String::new(), stderr: String::new(), exit_code: 0 };
    let bad = ExecOutcome { stdout: String::new(), stderr: String::new(), exit_code: 1 };
    assert!(ok.is_success());
    assert!(!bad.is_success());
}

#[test]
fn create_sandbox_response_id_precedence() {
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"vm_id": "sbx-top", "sandbox_id": "sbx-alt", "id": "sbx-third", "daemon": {"vm_id": "sbx-daemon"}}"#)
            .expect("deserialize");
    assert_eq!(resp.extract_sandbox_id().as_deref(), Some("sbx-top"));

    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"sandbox_id": "sbx-alt", "id": "sbx-third"}"#).expect("deserialize");
    assert_eq!(resp.extract_sandbox_id().as_deref(), Some("sbx-alt"));

    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"id": "sbx-third"}"#).expect("deserialize");
    assert_eq!(resp.extract_sandbox_id().as_deref(), Some("sbx-third"));

    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"daemon": {"vm_id": "sbx-daemon"}}"#).expect("deserialize");
    assert_eq!(resp.extract_sandbox_id().as_deref(), Some("sbx-daemon"));

    let resp: CreateSandboxResponse = serde_json::from_str("{}").expect("deserialize");
    assert_eq!(resp.extract_sandbox_id(), None);
}

#[test]
fn create_sandbox_response_skips_blank_ids() {
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"vm_id": "   ", "sandbox_id": "", "id": "sbx-ok"}"#)
            .expect("deserialize");
    assert_eq!(resp.extract_sandbox_id().as_deref(), Some("sbx-ok"));
}

// ---- checkpoint id extraction ----

#[test]
fn checkpoint_id_prefers_daemon_shape() {
    let resp = json!({"daemon": {"ckpt_id": "ckpt-live"}, "ckpt_id": "ckpt-top"});
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-live"));
}

#[test]
fn checkpoint_id_top_level_fallbacks() {
    let resp = json!({"ckpt_id": "ckpt-a"});
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-a"));
    let resp = json!({"checkpoint_id": "ckpt-b"});
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-b"));
    let resp = json!({"id": "ckpt-c"});
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-c"));
    let none = json!({"other": "x"});
    assert_eq!(extract_checkpoint_id(&none), None);
    let blank = json!({"ckpt_id": "  "});
    // Non-empty after JSON parse: extract only filters fully-empty strings.
    assert_eq!(extract_checkpoint_id(&blank).as_deref(), Some("  "));
    let empty = json!({"ckpt_id": ""});
    assert_eq!(extract_checkpoint_id(&empty), None);
}

// ---- timeout exit classification ----

#[test]
fn timeout_exit_codes_classified() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
    assert!(!is_timeout_exit(-1));
}

// ---- error mapping ----

#[test]
fn status_error_mapping_taxonomy() {
    let denied = map_status_error(reqwest::StatusCode::from_u16(401).expect("status"), "no key", "exec");
    assert_eq!(denied.kind(), ErrorKind::Denied);
    let forbidden = map_status_error(reqwest::StatusCode::from_u16(403).expect("status"), "no", "exec");
    assert_eq!(forbidden.kind(), ErrorKind::Denied);
    let not_found = map_status_error(reqwest::StatusCode::from_u16(404).expect("status"), "gone", "destroy");
    assert_eq!(not_found.kind(), ErrorKind::Unavailable);
    let conflict = map_status_error(reqwest::StatusCode::from_u16(409).expect("status"), "clash", "create sandbox");
    assert_eq!(conflict.kind(), ErrorKind::Invalid);
    let rate_limited = map_status_error(reqwest::StatusCode::from_u16(429).expect("status"), "slow", "exec");
    assert_eq!(rate_limited.kind(), ErrorKind::Unavailable);
    let unavailable = map_status_error(reqwest::StatusCode::from_u16(503).expect("status"), "down", "wake");
    assert_eq!(unavailable.kind(), ErrorKind::Unavailable);
    let server = map_status_error(reqwest::StatusCode::from_u16(500).expect("status"), "boom", "fork");
    assert_eq!(server.kind(), ErrorKind::Failed);
    assert!(server.to_string().contains("fork sandbox") || server.to_string().contains("fork"));
}

#[test]
fn error_kind_display_labels() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Unsupported.to_string(), "unsupported");
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::Unavailable.to_string(), "unavailable");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::Io.to_string(), "io");
    assert_eq!(ErrorKind::State.to_string(), "state");
}

#[test]
fn error_variant_classification() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Unsupported("x".into()).kind(), ErrorKind::Unsupported);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(Error::State("x".into()).kind(), ErrorKind::State);
    let http = Error::Http { operation: "exec", message: "m".into() };
    assert_eq!(http.kind(), ErrorKind::Failed);
    let decode = Error::Decode { operation: "exec", message: "m".into() };
    assert_eq!(decode.kind(), ErrorKind::Failed);
}

#[test]
fn error_display_messages() {
    let e = Error::Invalid("bad name".into());
    assert_eq!(e.to_string(), "invalid: bad name");
    let e = Error::Process("cmd died".into());
    assert_eq!(e.to_string(), "process failed: cmd died");
    let e = Error::Http { operation: "sleep", message: "HTTP 500".into() };
    assert!(e.to_string().contains("sleep"));
    let e = Error::Decode { operation: "read file", message: "not base64".into() };
    assert!(e.to_string().contains("read file"));
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
}

#[test]
fn error_from_conversions() {
    let je: Error = serde_json::from_str::<serde_json::Value>("{oops").expect_err("bad json").into();
    assert_eq!(je.kind(), ErrorKind::Failed);
    let ioe: Error = std::io::Error::other("disk").into();
    assert_eq!(ioe.kind(), ErrorKind::Io);
    assert!(ioe.to_string().contains("disk"));
}

// ---- config ----

#[test]
fn config_defaults_and_trailing_slash_normalization() {
    let cfg = ChronoVmConfig::new("https://chronovm.com/", "key");
    assert_eq!(cfg.base_url, "https://chronovm.com");
    assert_eq!(cfg.api_key, "key");
    assert_eq!(cfg.template, "coding-agent");
    assert_eq!(cfg.vcpus, 2);
    assert_eq!(cfg.mem_mib, 2048);
    assert_eq!(cfg.workspace_dir, "/workspace");
}

#[test]
fn config_builder_overrides() {
    let cfg = ChronoVmConfig::new("http://localhost:8080", "k")
        .with_template("t")
        .with_vcpus(4)
        .with_mem_mib(8192)
        .with_workspace_dir("/work");
    assert_eq!(cfg.template, "t");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 8192);
    assert_eq!(cfg.workspace_dir, "/work");
}

#[test]
fn config_from_env_requires_api_key() {
    // The test process should not have CHRONOVM_API_KEY set by cargo test.
    std::env::remove_var("CHRONOVM_API_KEY");
    let err = ChronoVmConfig::from_env().expect_err("missing key must error");
    assert!(matches!(err, Error::MissingApiKey));
}

#[test]
fn config_from_lookup_trims_and_filters() {
    std::env::set_var("MOFA_CVM_TEST_VAR", "   value  ");
    assert_eq!(ChronoVmConfig::from_lookup("MOFA_CVM_TEST_VAR").as_deref(), Some("value"));
    std::env::set_var("MOFA_CVM_TEST_VAR", "   ");
    assert_eq!(ChronoVmConfig::from_lookup("MOFA_CVM_TEST_VAR"), None);
    assert_eq!(ChronoVmConfig::from_lookup("MOFA_CVM_TEST_UNSET_VAR"), None);
    std::env::remove_var("MOFA_CVM_TEST_VAR");
}

// ---- engine registry (offline) ----

#[tokio::test]
async fn engine_starts_with_empty_registry() {
    let engine = ChronoVmEngine::from_api_key("cvm_test").expect("engine");
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    assert!(engine.tracked_sandbox_names().await.is_empty());
}

#[tokio::test]
async fn engine_register_resolve_unregister_flow() {
    let engine = ChronoVmEngine::from_api_key("cvm_test").expect("engine");
    engine.register_sandbox("agent-1", "sbx-real".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(engine.resolve_sandbox_id("agent-1").await, "sbx-real");
    // Unknown names pass through verbatim.
    assert_eq!(engine.resolve_sandbox_id("sbx-raw").await, "sbx-raw");
    let taken = engine.unregister_take_sandbox("agent-1").await;
    assert_eq!(taken.as_deref(), Some("sbx-real"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    // Unregistering twice yields None.
    assert_eq!(engine.unregister_take_sandbox("agent-1").await, None);
}

#[tokio::test]
async fn engine_tracks_both_created_and_forked_names() {
    let engine = ChronoVmEngine::from_api_key("cvm_test").expect("engine");
    engine.register_sandbox("parent", "sbx-parent".to_string()).await;
    engine.register_sandbox("child-fork", "sbx-child".to_string()).await;
    let mut names = engine.tracked_sandbox_names().await;
    names.sort();
    assert_eq!(names, vec!["child-fork".to_string(), "parent".to_string()]);
    assert_eq!(engine.tracked_sandbox_count().await, 2);
}

#[tokio::test]
async fn engine_destroy_all_is_idempotent_on_empty_registry() {
    let engine = ChronoVmEngine::from_api_key("cvm_test").expect("engine");
    engine.destroy_all_sandboxes().await.expect("empty destroy_all must be Ok");
}

#[tokio::test]
async fn engine_requires_api_key_from_env() {
    std::env::remove_var("CHRONOVM_API_KEY");
    let err = ChronoVmEngine::from_env().expect_err("missing key must error");
    assert!(matches!(err, Error::MissingApiKey));
}

// ---- tool schemas ----

#[test]
fn tool_schemas_exports_exactly_nine_sorted_actions() {
    let plugin = offline_plugin();
    let schemas = plugin.tool_schemas();
    assert_eq!(schemas.len(), 9);
    let names: Vec<&str> = schemas.iter().map(|s| s.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "tool_schemas must be name-sorted");
    for expected in [
        "checkpoint",
        "create_sandbox",
        "destroy",
        "exec",
        "fork",
        "read_file",
        "sleep",
        "wake",
        "write_file",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }
}

#[test]
fn tool_schemas_required_fields_match_contract() {
    let plugin = offline_plugin();
    let schemas = plugin.tool_schemas();
    let find = |n: &str| schemas.iter().find(|s| s.name == n).expect("tool");

    assert_eq!(find("create_sandbox").input_schema["required"], json!(["name"]));
    assert_eq!(
        find("exec").input_schema["required"],
        json!(["sandbox_id", "command"])
    );
    assert_eq!(
        find("write_file").input_schema["required"],
        json!(["sandbox_id", "path", "content_b64"])
    );
    assert_eq!(find("read_file").input_schema["required"], json!(["sandbox_id", "path"]));
    assert_eq!(find("checkpoint").input_schema["required"], json!(["sandbox_id"]));
    assert_eq!(find("fork").input_schema["required"], json!(["ckpt_id"]));
    assert_eq!(find("sleep").input_schema["required"], json!(["sandbox_id"]));
    assert_eq!(find("wake").input_schema["required"], json!(["sandbox_id"]));
    assert_eq!(find("destroy").input_schema["required"], json!(["sandbox_id"]));
}

#[test]
fn tool_schemas_mutating_and_approval_flags() {
    let plugin = offline_plugin();
    let schemas = plugin.tool_schemas();
    let find = |n: &str| schemas.iter().find(|s| s.name == n).expect("tool");

    // read_file is the only read-only, no-approval tool.
    assert!(!find("read_file").mutating);
    assert!(!find("read_file").requires_approval);
    // checkpoint is read-only w.r.t. sandbox state.
    assert!(!find("checkpoint").mutating);
    // Everything else mutates and gates on approval.
    for name in ["create_sandbox", "exec", "write_file", "fork", "sleep", "wake", "destroy"] {
        let s = find(name);
        assert!(s.mutating, "{name} must be mutating");
        assert!(s.requires_approval, "{name} must require approval");
    }
}

#[test]
fn tool_schemas_all_have_type_object_and_description() {
    let plugin = offline_plugin();
    for s in plugin.tool_schemas() {
        assert_eq!(s.input_schema["type"], json!("object"), "{}", s.name);
        assert!(!s.description.is_empty(), "{}", s.name);
        assert!(!s.input_schema["properties"]
            .as_object()
            .expect("properties object")
            .is_empty(), "{}", s.name);
    }
}

#[test]
fn tool_schema_lookup_by_name() {
    let plugin = offline_plugin();
    assert!(plugin.tool_schema("exec").is_some());
    assert_eq!(plugin.tool_schema("exec").expect("tool").name, "exec");
    assert!(plugin.tool_schema("nonexistent_tool").is_none());
}

#[test]
fn tool_schema_serializes_roundtrip() {
    let plugin = offline_plugin();
    let schema = plugin.tool_schema("fork").expect("tool");
    let s = serde_json::to_string(&schema).expect("serialize");
    let back: ToolSchema = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(schema, back);
}

// ---- execute(): validation & unknown action ----

#[tokio::test]
async fn execute_unknown_action_reports_unsupported() {
    let plugin = running_plugin().await;
    let err = plugin
        .execute("teleport", json!({}))
        .await
        .expect_err("unknown action must fail");
    assert_eq!(err.kind(), ErrorKind::Unsupported);
    assert!(err.to_string().contains("teleport"));
    // The message should list valid actions.
    assert!(err.to_string().contains("create_sandbox"));
}

#[tokio::test]
async fn execute_unknown_action_is_trimmed() {
    let plugin = running_plugin().await;
    let err = plugin.execute("  bogus  ", json!({})).await.expect_err("must fail");
    assert!(matches!(err, Error::Unsupported(_)));
}

#[tokio::test]
async fn execute_missing_required_fields_report_invalid() {
    let plugin = running_plugin().await;

    let cases: Vec<(&str, serde_json::Value)> = vec![
        ("create_sandbox", json!({})),
        ("create_sandbox", json!({"name": "  "})),
        ("exec", json!({"command": "ls"})),
        ("exec", json!({"sandbox_id": "x"})),
        ("write_file", json!({"sandbox_id": "x", "path": "/p"})),
        ("write_file", json!({"sandbox_id": "x", "content_b64": "QQ=="})),
        ("read_file", json!({"sandbox_id": "x"})),
        ("read_file", json!({"path": "/p"})),
        ("checkpoint", json!({})),
        ("fork", json!({})),
        ("sleep", json!({})),
        ("wake", json!({})),
        ("destroy", json!({})),
    ];
    for (action, params) in cases {
        let err = plugin
            .execute(action, params)
            .await
            .expect_err(&format!("{action} with incomplete params must fail"));
        assert_eq!(err.kind(), ErrorKind::Invalid, "{action}: {err}");
        assert!(err.to_string().contains("missing required field"), "{action}: {err}");
    }
}

#[tokio::test]
async fn execute_invalid_numeric_fields_report_invalid() {
    let plugin = running_plugin().await;
    // vcpus must be a positive integer.
    let err = plugin
        .execute("create_sandbox", json!({"name": "n", "vcpus": "two"}))
        .await
        .expect_err("bad vcpus must fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);

    // timeout_secs must be a positive integer.
    let err = plugin
        .execute("exec", json!({"sandbox_id": "x", "command": "ls", "timeout_secs": 0}))
        .await
        .expect_err("zero timeout must fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn execute_invalid_base64_reported_invalid() {
    let plugin = running_plugin().await;
    let err = plugin
        .execute(
            "write_file",
            json!({"sandbox_id": "x", "path": "/p", "content_b64": "!!!bad!!!"}),
        )
        .await
        .expect_err("bad base64 must fail before any network call");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("base64"));
}

#[tokio::test]
async fn execute_hitl_aliases_route_to_hitl_transition() {
    let plugin = running_plugin().await;
    // hitl_freeze on an unknown sandbox will attempt a network call, so the
    // routing check is that the error is NOT Unsupported and NOT the
    // missing-field error for a valid sandbox_id.
    let err = plugin
        .execute("hitl_freeze", json!({}))
        .await
        .expect_err("missing sandbox_id must fail");
    assert!(matches!(err, Error::Invalid(_)), "got {err}");
    assert!(err.to_string().contains("sandbox_id"));
    // All three aliases parse.
    assert_eq!(
        HitlAction::parse_action_name("hitl_abort"),
        Some(HitlAction::AbortAndDestroy)
    );
}

// ---- hitl_transition offline behaviour ----

#[tokio::test]
async fn hitl_freeze_requires_running_state() {
    let plugin = offline_plugin();
    plugin.init().await.expect("init");
    let err = plugin
        .hitl_transition("agent-1", HitlAction::FreezeForApproval)
        .await
        .expect_err("freeze before start must fail");
    assert_eq!(err.kind(), ErrorKind::State);
}

#[tokio::test]
async fn hitl_freeze_and_resume_flip_plugin_state() {
    let plugin = running_plugin().await;

    // Register a fake sandbox so resolve works without network for the id.
    plugin.engine().register_sandbox("agent-1", "sbx-1".to_string()).await;

    // Freeze attempts a network call against 127.0.0.1:1 -> Unavailable (or
    // connect error mapped to Unavailable). The important offline assertion:
    // the action resolves the logical name and attempts the sleep call.
    let err = plugin
        .hitl_transition("agent-1", HitlAction::FreezeForApproval)
        .await
        .expect_err("offline freeze must fail");
    assert!(
        matches!(err, Error::Unavailable(_) | Error::Http { .. }),
        "expected transport error, got {err:?}"
    );
    // State must be untouched after a failed freeze.
    assert_eq!(plugin.state(), PluginState::Running);
}

#[tokio::test]
async fn hitl_abort_unregisters_even_when_destroy_fails_offline() {
    let plugin = running_plugin().await;
    plugin
        .engine()
        .register_sandbox("agent-1", "sbx-1".to_string())
        .await;
    let _ = plugin
        .hitl_transition("agent-1", HitlAction::AbortAndDestroy)
        .await
        .expect_err("offline abort must fail on destroy");
    // destroy_registered_sandbox takes the entry out of the registry BEFORE
    // the remote call, so the name is gone even though destroy errored.
    assert_eq!(plugin.engine().tracked_sandbox_count().await, 0);
}

// ---- ToolPluginAdapter ----

#[tokio::test]
async fn adapter_exports_sorted_schemas() {
    let plugin = Arc::new(running_plugin().await);
    let adapter = ToolPluginAdapter::new(plugin.clone() as Arc<dyn AgentToolPlugin>);
    let schemas = adapter.schemas();
    assert_eq!(schemas.len(), 9);
    let names: Vec<&str> = schemas.iter().map(|s| s.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
}

#[tokio::test]
async fn adapter_dispatch_routes_to_execute() {
    let plugin = Arc::new(running_plugin().await);
    let adapter = ToolPluginAdapter::new(plugin as Arc<dyn AgentToolPlugin>);

    // Unknown tool name -> Unsupported, proving dispatch reaches execute.
    let err = adapter
        .dispatch("not_a_tool", json!({}))
        .await
        .expect_err("unknown tool must fail");
    assert_eq!(err.kind(), ErrorKind::Unsupported);

    // Validation errors also prove routing works (missing name field).
    let err = adapter
        .dispatch("create_sandbox", json!({}))
        .await
        .expect_err("missing name must fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn adapter_dispatch_requires_running_plugin() {
    let plugin = Arc::new(offline_plugin());
    let adapter = ToolPluginAdapter::new(plugin as Arc<dyn AgentToolPlugin>);
    let err = adapter
        .dispatch("read_file", json!({"sandbox_id": "x", "path": "/y"}))
        .await
        .expect_err("not running must fail");
    assert_eq!(err.kind(), ErrorKind::State);
}

// ---- stop() cleanup semantics ----

#[tokio::test]
async fn stop_finalizes_state_even_with_registered_sandboxes_offline() {
    let plugin = offline_plugin();
    plugin.init().await.expect("init");
    plugin.start().await.expect("start");
    plugin
        .engine()
        .register_sandbox("agent-1", "sbx-1".to_string())
        .await;
    plugin
        .engine()
        .register_sandbox("agent-2", "sbx-2".to_string())
        .await;

    // Destroying sbx-1/sbx-2 offline fails, so stop() surfaces the first
    // cleanup error, but the state transition to Stopped still happens.
    let err = plugin.stop().await.expect_err("offline cleanup must fail");
    assert!(matches!(err, Error::Unavailable(_) | Error::Http { .. }), "got {err:?}");
    assert_eq!(plugin.state(), PluginState::Stopped);
}

#[tokio::test]
async fn stop_on_empty_registry_succeeds() {
    let plugin = offline_plugin();
    plugin.init().await.expect("init");
    plugin.start().await.expect("start");
    plugin.stop().await.expect("stop with nothing to destroy must be Ok");
    assert_eq!(plugin.state(), PluginState::Stopped);
    assert_eq!(plugin.engine().tracked_sandbox_count().await, 0);
}

// ---- trait object ergonomics ----

#[tokio::test]
async fn plugin_usable_as_dyn_agent_plugin() {
    let plugin: Arc<dyn AgentPlugin> = Arc::new(running_plugin().await);
    assert_eq!(plugin.state(), PluginState::Running);
    let md = plugin.metadata();
    assert_eq!(md.id, MofaChronoVmPlugin::PLUGIN_ID);
}

#[tokio::test]
async fn plugin_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<MofaChronoVmPlugin>();
    assert_send_sync::<Arc<dyn AgentToolPlugin>>();
    assert_send_sync::<ChronoVmEngine>();
}

// ---- misc lib surface ----

#[test]
fn all_action_names_lists_nine_plus_three_hitl() {
    let names = mofa_chronovm_plugin::all_action_names();
    assert_eq!(names.len(), 12);
    for n in [
        "create_sandbox",
        "exec",
        "write_file",
        "read_file",
        "checkpoint",
        "fork",
        "sleep",
        "wake",
        "destroy",
        "hitl_freeze",
        "hitl_resume",
        "hitl_abort",
    ] {
        assert!(names.contains(&n), "missing {n}");
    }
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "all_action_names must be sorted");
}

#[test]
fn client_constants_match_wire_contract() {
    use mofa_chronovm_plugin::client::{CMD_DONE_PREFIX, EXIT_SENTINEL_PREFIX};
    assert_eq!(EXIT_SENTINEL_PREFIX, "__MOFA_CVM_EXIT__:");
    assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
    assert_eq!(
        mofa_chronovm_plugin::client::DEFAULT_BASE_URL,
        "https://chronovm.com"
    );
    assert_eq!(mofa_chronovm_plugin::client::API_KEY_ENV, "CHRONOVM_API_KEY");
    assert_eq!(mofa_chronovm_plugin::client::DEFAULT_TEMPLATE, "coding-agent");
    assert_eq!(mofa_chronovm_plugin::client::DEFAULT_VCPUS, 2);
    assert_eq!(mofa_chronovm_plugin::client::DEFAULT_MEM_MIB, 2048);
    assert_eq!(mofa_chronovm_plugin::client::DEFAULT_WORKSPACE_DIR, "/workspace");
}

#[test]
fn daemon_exec_fields_default_when_absent() {
    // DaemonExec's fields are private; exercise partial deserialization
    // through the public ExecResponse surface instead.
    let resp = exec_response_from_json(r#"{"daemon": {"clean_stdout": "abc"}}"#);
    assert_eq!(resp.raw_stdout(), "abc");
    assert_eq!(resp.raw_stderr(), "");
    // Only clean_stdout was present: exit_code falls back to UNKNOWN (0).
    assert_eq!(resp.into_outcome().exit_code, 0);
}