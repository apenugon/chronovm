//! Thorough offline unit tests for `deskduet-chronovm-backend`:
//! `DesktopFlavor`, `DesktopState`, `HealthReport`, `ClipboardPayload`,
//! `TypeRequest`, client framing, base64, `DaemonExec` parsing, config, and
//! error mapping. No network required.

use deskduet_chronovm_backend::{
    build_command_with_timeout, build_http_client, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ClipboardPayload, ChronoVmConfig, ChronoVmDeskDuetBackend, ChronoVmEngine,
    CreateSandboxResponse, DaemonExec, DeskDuetBackend, DesktopFlavor, DesktopState, Error,
    ErrorKind, ExecOutcome, ExecResponse, HealthReport, TypeRequest, API_KEY_ENV, BASE_URL_ENV,
    CLIPBOARD_FILE_PATH, CMD_DONE_PREFIX, DEFAULT_AGENT_TEMPLATE, DEFAULT_BASE_URL,
    DEFAULT_DESKTOP_TEMPLATE, DEFAULT_MEM_MIB, DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR,
    EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE, VNCD_PORT,
};

/// Serializes the process-wide env-var tests (std env is global state).
static ENV_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

// ---- DesktopFlavor ----

#[test]
fn flavor_as_str_wire_names() {
    assert_eq!(DesktopFlavor::Xvnc.as_str(), "xvnc");
    assert_eq!(DesktopFlavor::Labwc.as_str(), "labwc");
    assert_eq!(DesktopFlavor::Gnome.as_str(), "gnome");
    assert_eq!(DesktopFlavor::ChronoVmKvm.as_str(), "chronovm-kvm");
}

#[test]
fn flavor_display_matches_as_str() {
    for f in [
        DesktopFlavor::Xvnc,
        DesktopFlavor::Labwc,
        DesktopFlavor::Gnome,
        DesktopFlavor::ChronoVmKvm,
    ] {
        assert_eq!(f.to_string(), f.as_str());
    }
}

#[test]
fn flavor_parse_canonical_names() {
    assert_eq!(DesktopFlavor::parse("xvnc"), Some(DesktopFlavor::Xvnc));
    assert_eq!(DesktopFlavor::parse("labwc"), Some(DesktopFlavor::Labwc));
    assert_eq!(DesktopFlavor::parse("gnome"), Some(DesktopFlavor::Gnome));
    assert_eq!(
        DesktopFlavor::parse("chronovm-kvm"),
        Some(DesktopFlavor::ChronoVmKvm)
    );
}

#[test]
fn flavor_parse_aliases_and_case() {
    assert_eq!(DesktopFlavor::parse("Xfce4"), Some(DesktopFlavor::Xvnc));
    assert_eq!(DesktopFlavor::parse("X11"), Some(DesktopFlavor::Xvnc));
    assert_eq!(DesktopFlavor::parse(" WAYLAND "), Some(DesktopFlavor::Labwc));
    assert_eq!(DesktopFlavor::parse("KVM"), Some(DesktopFlavor::ChronoVmKvm));
    assert_eq!(DesktopFlavor::parse("ChronoVM"), Some(DesktopFlavor::ChronoVmKvm));
    assert_eq!(DesktopFlavor::parse("nonsense"), None);
    assert_eq!(DesktopFlavor::parse(""), None);
}

#[test]
fn flavor_roundtrips_through_as_str() {
    for f in [
        DesktopFlavor::Xvnc,
        DesktopFlavor::Labwc,
        DesktopFlavor::Gnome,
        DesktopFlavor::ChronoVmKvm,
    ] {
        assert_eq!(DesktopFlavor::parse(f.as_str()), Some(f));
    }
}

#[test]
fn flavor_is_copy_and_eq() {
    let a = DesktopFlavor::Labwc;
    let b = a; // Copy
    assert_eq!(a, b);
    assert_ne!(DesktopFlavor::Gnome, DesktopFlavor::Labwc);
}

// ---- DesktopState ----

#[test]
fn state_as_str_wire_names() {
    assert_eq!(DesktopState::Starting.as_str(), "starting");
    assert_eq!(DesktopState::Running.as_str(), "running");
    assert_eq!(DesktopState::Sleeping.as_str(), "sleeping");
    assert_eq!(DesktopState::Resetting.as_str(), "resetting");
    assert_eq!(DesktopState::Stopped.as_str(), "stopped");
}

#[test]
fn state_display_matches_as_str() {
    for s in [
        DesktopState::Starting,
        DesktopState::Running,
        DesktopState::Sleeping,
        DesktopState::Resetting,
        DesktopState::Stopped,
    ] {
        assert_eq!(s.to_string(), s.as_str());
    }
}

#[test]
fn state_parse_vncd_verdicts() {
    // vncd's /api/health serves `success`/`unhealthy`.
    assert_eq!(DesktopState::parse("healthy"), Some(DesktopState::Running));
    assert_eq!(DesktopState::parse("ready"), Some(DesktopState::Running));
    assert_eq!(DesktopState::parse("ok"), Some(DesktopState::Running));
    assert_eq!(DesktopState::parse("STOPPED"), Some(DesktopState::Stopped));
    assert_eq!(DesktopState::parse("hibernated"), Some(DesktopState::Sleeping));
    assert_eq!(DesktopState::parse("restarting"), Some(DesktopState::Resetting));
    assert_eq!(DesktopState::parse("bogus"), None);
}

#[test]
fn state_roundtrips_through_as_str() {
    for s in [
        DesktopState::Starting,
        DesktopState::Running,
        DesktopState::Sleeping,
        DesktopState::Resetting,
        DesktopState::Stopped,
    ] {
        assert_eq!(DesktopState::parse(s.as_str()), Some(s));
    }
}

#[test]
fn state_billable_semantics() {
    assert!(DesktopState::Starting.is_billable());
    assert!(DesktopState::Running.is_billable());
    assert!(DesktopState::Resetting.is_billable());
    assert!(!DesktopState::Sleeping.is_billable());
    assert!(!DesktopState::Stopped.is_billable());
}

// ---- HealthReport ----

#[test]
fn health_report_new_sets_defaults() {
    let h = HealthReport::new(true, DesktopState::Running, "sbx-1", "desktop-agent");
    assert!(h.ok);
    assert_eq!(h.state, DesktopState::Running);
    assert_eq!(h.sandbox_id, "sbx-1");
    assert_eq!(h.template, "desktop-agent");
    assert_eq!(h.billing_rate, "active");
}

#[test]
fn health_report_struct_update_and_equality() {
    let a = HealthReport::new(false, DesktopState::Stopped, "sbx-x", DEFAULT_AGENT_TEMPLATE);
    let b = a.clone();
    assert_eq!(a, b);
    let mut c = a.clone();
    c.ok = true;
    assert_ne!(a, c);
    assert!(!c.ok || c.state == DesktopState::Stopped);
}

#[test]
fn health_report_billing_rate_is_static() {
    let h = HealthReport::new(true, DesktopState::Sleeping, "s", "t");
    let rate: &'static str = h.billing_rate;
    assert_eq!(rate, "active");
}

// ---- ClipboardPayload ----

#[test]
fn clipboard_payload_new_and_byte_len() {
    let p = ClipboardPayload::new("hello");
    assert_eq!(p.text, "hello");
    assert_eq!(p.byte_len(), 5);
    assert_eq!(ClipboardPayload::new("").byte_len(), 0);
    // UTF-8: byte length, not char count.
    assert_eq!(ClipboardPayload::new("héllo").byte_len(), 6);
}

#[test]
fn clipboard_payload_serde_roundtrip() {
    let p = ClipboardPayload::new("text\nwith\nnewlines");
    let json = serde_json::to_string(&p).expect("serialize");
    assert!(json.contains("\"text\""));
    let back: ClipboardPayload = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, p);
}

#[test]
fn clipboard_payload_deserialize_from_vncd_shape() {
    // vncd's clipboard channel speaks {"text","initial"}; extra fields must
    // be ignored.
    let p: ClipboardPayload =
        serde_json::from_str(r#"{"text":"hi","initial":true}"#).expect("deserialize");
    assert_eq!(p.text, "hi");
}

// ---- TypeRequest ----

#[test]
fn type_request_new_has_no_delay() {
    let t = TypeRequest::new("print(\"duet\")");
    assert_eq!(t.text, "print(\"duet\")");
    assert_eq!(t.delay_ms, None);
}

#[test]
fn type_request_max_text_chars_is_4096() {
    assert_eq!(TypeRequest::max_text_chars(), 4096);
}

#[test]
fn type_request_serde_omits_none_delay() {
    let t = TypeRequest::new("abc");
    let json = serde_json::to_string(&t).expect("serialize");
    assert_eq!(json, r#"{"text":"abc"}"#);
}

#[test]
fn type_request_serde_keeps_some_delay() {
    let t = TypeRequest {
        text: "abc".into(),
        delay_ms: Some(10),
    };
    let json = serde_json::to_string(&t).expect("serialize");
    assert_eq!(json, r#"{"text":"abc","delay_ms":10}"#);
    let back: TypeRequest = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, t);
}

#[test]
fn type_request_deserialize_missing_delay_is_none() {
    let t: TypeRequest = serde_json::from_str(r#"{"text":"x"}"#).expect("deserialize");
    assert_eq!(t.delay_ms, None);
}

// ---- shell quoting ----

#[test]
fn shell_quote_plain() {
    assert_eq!(shell_quote("abc"), "'abc'");
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    // "'" quoted => '' + '\'' + ''
    assert_eq!(shell_quote("'"), "''\\'''"  );
}

#[test]
fn shell_quote_preserves_specials_inside_quotes() {
    let q = shell_quote("$HOME; rm -rf / `id` \"x\" \\.");
    assert!(q.starts_with('\'') && q.ends_with('\''));
    assert!(q.contains("$HOME"));
    assert!(q.contains(';'));
}

// ---- command builders ----

#[test]
fn build_command_with_timeout_no_cwd_no_timeout() {
    assert_eq!(build_command_with_timeout("ls", None, None), "ls");
    assert_eq!(build_command_with_timeout("ls", Some("  "), None), "ls");
}

#[test]
fn build_command_with_timeout_cwd_only() {
    let cmd = build_command_with_timeout("ls -la", Some("/workspace"), None);
    assert_eq!(cmd, "cd '/workspace' && ls -la");
}

#[test]
fn build_command_with_timeout_wraps_in_sh_c() {
    let cmd = build_command_with_timeout("ls", Some("/tmp"), Some(30));
    assert_eq!(cmd, "timeout 30 sh -c 'cd '\\''/tmp'\\'' && ls'");
    assert!(cmd.contains("timeout 30"));
    assert!(cmd.starts_with("timeout 30 sh -c '"));
}

#[test]
fn build_command_zero_timeout_is_ignored() {
    let cmd = build_command_with_timeout("ls", None, Some(0));
    assert_eq!(cmd, "ls");
}

#[test]
fn build_wrapped_command_sentinel_shape() {
    let w = build_wrapped_command("echo hi");
    assert!(w.contains("(echo hi)"));
    assert!(w.contains("__rc=$?;"));
    assert!(w.contains(EXIT_SENTINEL_PREFIX));
    // %s + "$__rc" as separate argv, never interpolated inside single quotes.
    assert!(w.contains("printf '\\n__DESKDUET_CVM_EXIT__:%s\\n' \"$__rc\""));
    assert!(!w.contains("__DESKDUET_CVM_EXIT__:$__rc"));
}

#[test]
fn build_write_file_script_shape() {
    let s = build_write_file_script("/workspace/a.txt", "QUJD");
    assert!(s.starts_with("mkdir -p \"$(dirname '/workspace/a.txt')\""));
    assert!(s.contains("| base64 -d > '/workspace/a.txt'"));
    assert!(s.contains("'QUJD'"));
}

#[test]
fn build_read_file_script_shape() {
    assert_eq!(build_read_file_script("/workspace/a.txt"), "base64 '/workspace/a.txt'");
}

#[test]
fn build_mkdir_script_shape() {
    assert_eq!(build_mkdir_script("/workspace/sub"), "mkdir -p '/workspace/sub'");
}

// ---- sentinel framing ----

#[test]
fn extract_exit_code_strips_adapter_sentinel() {
    let (clean, code) = extract_exit_code("hello\nworld\n__DESKDUET_CVM_EXIT__:42\n");
    assert_eq!(clean, "hello\nworld\n");
    assert_eq!(code, 42);
}

#[test]
fn extract_exit_code_strips_guest_daemon_marker() {
    let (clean, code) = extract_exit_code("__CMD_DONE__:7");
    assert_eq!(clean, "");
    assert_eq!(code, 7);
}

#[test]
fn extract_exit_code_adapter_wins_over_guest() {
    let (_, code) = extract_exit_code("__CMD_DONE__:7\n__DESKDUET_CVM_EXIT__:9");
    assert_eq!(code, 9);
}

#[test]
fn extract_exit_code_default_zero_when_absent() {
    let (clean, code) = extract_exit_code("just output");
    assert_eq!(clean, "just output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(UNKNOWN_EXIT_CODE, 0);
}

#[test]
fn extract_exit_code_ignores_malformed_sentinel() {
    let (_, code) = extract_exit_code("__DESKDUET_CVM_EXIT__:notanumber");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
}

#[test]
fn extract_exit_code_empty_output_no_trailing_newline() {
    let (clean, _) = extract_exit_code("");
    assert_eq!(clean, "");
}

// ---- base64 ----

#[test]
fn base64_roundtrip() {
    let bytes = b"DeskDuet \xc3\xa9 on ChronoVM \x00\xff binary";
    let enc = encode_base64(bytes);
    assert!(!enc.contains('\n'));
    let dec = decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, bytes);
}

#[test]
fn base64_lenient_strips_wrapped_whitespace() {
    let enc = encode_base64(&[0xABu8; 200]);
    // Linux base64 wraps at 76 columns; add CRLF noise like the guest emits.
    let wrapped: String = enc
        .as_bytes()
        .chunks(76)
        .map(|c| format!("{}\r\n", std::str::from_utf8(c).expect("ascii")))
        .collect();
    let dec = decode_base64_lenient(&wrapped).expect("decode");
    assert_eq!(dec.len(), 200);
    assert!(dec.iter().all(|&b| b == 0xAB));
}

#[test]
fn base64_lenient_empty_is_empty_vec() {
    assert_eq!(decode_base64_lenient("  \n "), Some(Vec::new()));
}

#[test]
fn base64_lenient_invalid_is_none() {
    assert_eq!(decode_base64_lenient("!!!not base64!!!"), None);
}

// ---- ExecResponse / DaemonExec parsing ----

#[test]
fn exec_response_prefers_daemon_clean_stdout() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"stdout":"top","stderr":"e","exit_code":1,
            "daemon":{"clean_stdout":"clean","stdout":"d","stderr":"de","exit_code":3}}"#,
    )
    .expect("parse");
    assert_eq!(resp.raw_stdout(), "clean");
    assert_eq!(resp.raw_stderr(), "de");
    assert_eq!(resp.daemon_exit_code(), 3);
}

#[test]
fn exec_response_falls_back_to_top_level() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"stdout":"top","stderr":"toperr","exit_code":5}"#)
            .expect("parse");
    assert_eq!(resp.raw_stdout(), "top");
    assert_eq!(resp.raw_stderr(), "toperr");
    assert_eq!(resp.daemon_exit_code(), 5);
}

#[test]
fn exec_response_daemon_stdout_second_preference() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"daemon":{"stdout":"only-daemon-stdout"}}"#).expect("parse");
    assert_eq!(resp.raw_stdout(), "only-daemon-stdout");
    assert_eq!(resp.daemon_exit_code(), UNKNOWN_EXIT_CODE);
}

#[test]
fn exec_response_empty_object_defaults() {
    let resp: ExecResponse = serde_json::from_str("{}").expect("parse");
    assert_eq!(resp.raw_stdout(), "");
    assert_eq!(resp.raw_stderr(), "");
    assert_eq!(resp.daemon_exit_code(), UNKNOWN_EXIT_CODE);
}

#[test]
fn exec_response_into_outcome_uses_sentinel() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"daemon":{"clean_stdout":"out\n__DESKDUET_CVM_EXIT__:3\n","stderr":""}}"#,
    )
    .expect("parse");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 3);
    assert_eq!(outcome.stdout, "out\n");
    assert!(!outcome.is_success());
}

#[test]
fn exec_response_into_outcome_without_sentinel_uses_daemon_exit() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"daemon":{"clean_stdout":"out","exit_code":9}}"#,
    )
    .expect("parse");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 9);
}

#[test]
fn daemon_exec_deserialize_missing_fields() {
    let d: DaemonExec = serde_json::from_str(r#"{"exit_code":0}"#).expect("parse");
    assert_eq!(d.exit_code, Some(0));
    assert!(d.clean_stdout.is_none());
    assert!(d.stdout.is_none());
    assert!(d.stderr.is_none());
}

#[test]
fn exec_outcome_helpers() {
    let ok = ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(ok.is_success());
    let fail = ExecOutcome {
        stdout: String::new(),
        stderr: "boom".into(),
        exit_code: 1,
    };
    assert!(!fail.is_success());
}

// ---- checkpoint id extraction ----

#[test]
fn checkpoint_id_prefers_daemon() {
    let v = serde_json::json!({"daemon":{"ckpt_id":"ckpt-1"},"id":"other"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-1"));
}

#[test]
fn checkpoint_id_top_level_fallbacks() {
    let v = serde_json::json!({"ckpt_id":"ck"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ck"));
    let v2 = serde_json::json!({"checkpoint_id":"ck2"});
    assert_eq!(extract_checkpoint_id(&v2).as_deref(), Some("ck2"));
    let v3 = serde_json::json!({"id":"ck3"});
    assert_eq!(extract_checkpoint_id(&v3).as_deref(), Some("ck3"));
    assert_eq!(extract_checkpoint_id(&serde_json::json!({})), None);
}

#[test]
fn checkpoint_id_ignores_empty_strings() {
    let v = serde_json::json!({"daemon":{"ckpt_id":""},"ckpt_id":"real"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("real"));
}

// ---- create sandbox response ----

#[test]
fn create_response_prefers_top_level_over_daemon() {
    let resp: CreateSandboxResponse = serde_json::from_str(
        r#"{"vm_id":"sbx-public","daemon":{"vm_id":"tenant-prefixed"}}"#,
    )
    .expect("parse");
    assert_eq!(resp.extract_sandbox_id().as_deref(), Some("sbx-public"));
}

#[test]
fn create_response_field_order() {
    let a: CreateSandboxResponse =
        serde_json::from_str(r#"{"sandbox_id":"sbx-a"}"#).expect("parse");
    assert_eq!(a.extract_sandbox_id().as_deref(), Some("sbx-a"));
    let b: CreateSandboxResponse = serde_json::from_str(r#"{"id":"sbx-b"}"#).expect("parse");
    assert_eq!(b.extract_sandbox_id().as_deref(), Some("sbx-b"));
    let c: CreateSandboxResponse =
        serde_json::from_str(r#"{"daemon":{"vm_id":"sbx-c"}}"#).expect("parse");
    assert_eq!(c.extract_sandbox_id().as_deref(), Some("sbx-c"));
    let d: CreateSandboxResponse = serde_json::from_str("{}").expect("parse");
    assert_eq!(d.extract_sandbox_id(), None);
}

// ---- config ----

#[test]
fn config_new_defaults() {
    let c = ChronoVmConfig::new("https://chronovm.com/", "key");
    assert_eq!(c.base_url, "https://chronovm.com");
    assert_eq!(c.template, DEFAULT_DESKTOP_TEMPLATE);
    assert_eq!(DEFAULT_DESKTOP_TEMPLATE, "desktop-agent");
    assert_eq!(DEFAULT_AGENT_TEMPLATE, "coding-agent");
    assert_eq!(c.vcpus, DEFAULT_VCPUS);
    assert_eq!(c.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(c.workspace_dir, DEFAULT_WORKSPACE_DIR);
}

#[test]
fn config_builders() {
    let c = ChronoVmConfig::new(DEFAULT_BASE_URL, "key")
        .with_template(DEFAULT_AGENT_TEMPLATE)
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/work");
    assert_eq!(c.template, DEFAULT_AGENT_TEMPLATE);
    assert_eq!(c.vcpus, 4);
    assert_eq!(c.mem_mib, 4096);
    assert_eq!(c.workspace_dir, "/work");
}

#[test]
fn config_vncd_base_url() {
    let c = ChronoVmConfig::new("https://chronovm.com", "key");
    assert_eq!(VNCD_PORT, 80);
    assert_eq!(c.vncd_base_url(), "http://127.0.0.1:80");
}

#[test]
fn config_from_env_missing_and_present() {
    // Runs under a dedicated mutex so the process-wide env stays coherent.
    let _guard = ENV_TEST_LOCK.lock().expect("env lock");
    // Unset the key for this test's process view.
    std::env::remove_var(API_KEY_ENV);
    let err = ChronoVmConfig::from_env().expect_err("missing key must error");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    let msg = err.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));

    std::env::set_var(API_KEY_ENV, "env-key");
    std::env::set_var(BASE_URL_ENV, "https://edge.example.com/");
    let c = ChronoVmConfig::from_env().expect("env config");
    std::env::remove_var(API_KEY_ENV);
    std::env::remove_var(BASE_URL_ENV);
    assert_eq!(c.api_key, "env-key");
    assert_eq!(c.base_url, "https://edge.example.com");
    assert_eq!(c.template, DEFAULT_DESKTOP_TEMPLATE);
}

#[test]
fn config_from_lookup_filters_empty() {
    let _guard = ENV_TEST_LOCK.lock().expect("env lock");
    std::env::set_var("DESDUET_TEST_VAR", "   ");
    assert_eq!(ChronoVmConfig::from_lookup("DESDUET_TEST_VAR"), None);
    std::env::set_var("DESDUET_TEST_VAR", " value ");
    assert_eq!(
        ChronoVmConfig::from_lookup("DESDUET_TEST_VAR").as_deref(),
        Some("value")
    );
    std::env::remove_var("DESDUET_TEST_VAR");
}

// ---- error mapping ----

#[test]
fn map_status_error_classification() {
    let e = map_status_error(reqwest::StatusCode::from_u16(401).expect("status"), "no", "op");
    assert_eq!(e.kind(), ErrorKind::Denied);
    let e = map_status_error(reqwest::StatusCode::from_u16(404).expect("status"), "nf", "op");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
    let e = map_status_error(reqwest::StatusCode::from_u16(409).expect("status"), "cf", "op");
    assert_eq!(e.kind(), ErrorKind::Invalid);
    let e = map_status_error(reqwest::StatusCode::from_u16(429).expect("status"), "rl", "op");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
    let e = map_status_error(reqwest::StatusCode::from_u16(503).expect("status"), "down", "op");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
    let e = map_status_error(reqwest::StatusCode::from_u16(500).expect("status"), "oops", "op");
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("op"));
}

#[test]
fn timeout_exit_detection() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
    assert!(!is_timeout_exit(125));
}

#[test]
fn error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Unsupported.to_string(), "unsupported");
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::Unavailable.to_string(), "unavailable");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::Io.to_string(), "io");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn error_variants_classify() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Unsupported("x".into()).kind(), ErrorKind::Unsupported);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(
        Error::Process("x".into()).kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Timeout("x".into()).kind(),
        ErrorKind::Timeout
    );
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
    assert_eq!(
        Error::Vncd {
            operation: "type",
            message: "500".into()
        }
        .kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::UnknownDesktop("duet".into()).kind(),
        ErrorKind::Invalid
    );
}

#[test]
fn error_display_messages() {
    let e = Error::Vncd {
        operation: "type text",
        message: "HTTP 503".into(),
    };
    assert!(e.to_string().contains("vncd type text"));
    let e = Error::UnknownDesktop("duet-9".into());
    assert!(e.to_string().contains("duet-9"));
    let e = Error::Http {
        operation: "create sandbox",
        message: "timeout".into(),
    };
    assert!(e.to_string().contains("ChronoVM create sandbox"));
    let e = Error::Decode {
        operation: "checkpoint",
        message: "missing".into(),
    };
    assert!(e.to_string().contains("ChronoVM checkpoint response"));
}

#[test]
fn error_from_conversions() {
    let e: Error = serde_json::from_str::<serde_json::Value>("{").expect_err("bad json").into();
    assert_eq!(e.kind(), ErrorKind::Failed);
    let io = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
    let e: Error = io.into();
    assert_eq!(e.kind(), ErrorKind::Io);
}

// ---- engine + backend wiring (offline) ----

fn test_engine() -> ChronoVmEngine {
    ChronoVmEngine::new(ChronoVmConfig::new(DEFAULT_BASE_URL, "test-key"))
        .expect("engine builds")
}

#[tokio::test]
async fn engine_registry_registers_created_and_forked_names() {
    let engine = test_engine();
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    engine.register_sandbox("duet-a", "sbx-a".into()).await;
    engine
        .register_sandbox_with_template("duet-b", "sbx-b".into(), "coding-agent")
        .await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(
        engine.tracked_sandbox_names().await,
        vec!["duet-a".to_string(), "duet-b".to_string()]
    );
    assert_eq!(engine.resolve_sandbox_id("duet-a").await, "sbx-a");
    // Untracked names pass through unchanged (raw-id escape hatch).
    assert_eq!(engine.resolve_sandbox_id("sbx-raw").await, "sbx-raw");
    assert!(engine.is_tracked("duet-a").await);
    assert!(!engine.is_tracked("duet-z").await);
    assert_eq!(
        engine.template_for("duet-b").await.as_deref(),
        Some("coding-agent")
    );
    assert_eq!(engine.template_for("duet-a").await, None);
}

#[tokio::test]
async fn engine_unregister_take_removes_registry_entry() {
    let engine = test_engine();
    engine.register_sandbox("n", "sbx-n".into()).await;
    assert_eq!(
        engine.unregister_take_sandbox("n").await.as_deref(),
        Some("sbx-n")
    );
    assert_eq!(engine.unregister_take_sandbox("n").await, None);
    assert_eq!(engine.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn backend_destroy_unknown_desktop_is_noop_ok() {
    let backend = ChronoVmDeskDuetBackend::from_api_key("k").expect("backend builds");
    // Destroy of a never-registered name must not error (idempotent).
    backend.destroy("ghost").await.expect("idempotent destroy");
}

#[tokio::test]
async fn backend_ops_on_unknown_desktop_error() {
    let backend = ChronoVmDeskDuetBackend::from_api_key("k").expect("backend builds");
    let err = backend
        .health("nobody")
        .await
        .expect_err("unknown desktop");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("nobody"));
    let err = backend
        .exec("nobody", "ls", None, None)
        .await
        .expect_err("unknown desktop");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    let err = backend
        .get_clipboard("nobody")
        .await
        .expect_err("unknown desktop");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn backend_tracks_forked_registry_via_engine() {
    let backend = ChronoVmDeskDuetBackend::from_api_key("k").expect("backend builds");
    let engine = backend.engine().clone();
    // Simulate the registry effects of spawn + fork.
    engine.register_sandbox_with_template("duet-1", "sbx-1".into(), "coding-agent").await;
    engine
        .register_sandbox_with_template("duet-2", "sbx-2".into(), "ckpt-9")
        .await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(engine.resolve_sandbox_id("duet-2").await, "sbx-2");
    // Clipboard fallback path constant.
    assert_eq!(CLIPBOARD_FILE_PATH, "/workspace/.deskduet-clipboard");
}

#[test]
fn fixture_client_builds() {
    let client = build_http_client("deskduet-test/0.0.0").expect("client builds");
    // Production pool settings: no idle connections kept per host.
    let _ = client;
}

#[test]
fn sentinel_constants_framing() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__DESKDUET_CVM_EXIT__:");
    assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
}
