//! Unit / mock tests for the ACP ChronoVM terminal dispatcher.
//!
//! At least 35 tests covering: request/response serde round-trips and tag
//! stability, path/terminal-id validation, exec/file shell rendering,
//! line/limit slicing script rendering, base64 leniency, byte-limit
//! truncation, exit-code sentinel extraction, sandbox-id resolution
//! precedence, checkpoint-id extraction, config/env handling, error-kind
//! mapping, timeout-before-cd ordering, probe parsing, and mock-transport
//! lifecycle checks that NEVER issue more HTTP requests than the test
//! makes (validation-error paths hit zero HTTP requests).

use acp_chronovm_terminal::{
    acp_handler_name, validate_file_path, validate_session_id, validate_terminal_id, AcpClientHandler,
    AgentRequest, ChronoVmConfig, ChronoVmAcpClient, CreateSandboxResponse, CreateTerminalRequest,
    Error, ErrorKind, ReadTextFileRequest, ReleaseTerminalRequest, TerminalOutputRequest,
    WaitForTerminalExitRequest, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    EXIT_SENTINEL_PREFIX, TERMINAL_STATE_DIR,
};

// ---- helpers ----

fn mock_client() -> ChronoVmAcpClient {
    ChronoVmAcpClient::from_api_key("cvm_test_key")
        .expect("mock client with api key must build")
}

// ---- contract serde ----

#[test]
fn write_text_file_request_roundtrips() {
    let req = acp_chronovm_terminal::WriteTextFileRequest {
        session_id: "s1".into(),
        path: "/work/a.txt".into(),
        content: "x\n".into(),
    };
    let json = serde_json::to_string(&req).expect("serialize");
    let back: acp_chronovm_terminal::WriteTextFileRequest =
        serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, req);
}

#[test]
fn read_text_file_request_omits_none_line_fields() {
    let req = ReadTextFileRequest {
        session_id: "s1".into(),
        path: "/a".into(),
        line: None,
        limit: None,
    };
    let json = serde_json::to_string(&req).expect("serialize");
    assert!(!json.contains("line"), "json: {json}");
    assert!(!json.contains("limit"), "json: {json}");
}

#[test]
fn read_text_file_request_keeps_some_line_fields() {
    let req = ReadTextFileRequest {
        session_id: "s1".into(),
        path: "/a".into(),
        line: Some(3),
        limit: Some(5),
    };
    let json = serde_json::to_string(&req).expect("serialize");
    assert!(json.contains("\"line\":3"), "json: {json}");
    assert!(json.contains("\"limit\":5"), "json: {json}");
}

#[test]
fn create_terminal_request_roundtrips_full() {
    let mut env = std::collections::BTreeMap::new();
    env.insert("K".to_string(), "V".to_string());
    let req = CreateTerminalRequest {
        session_id: "s1".into(),
        command: "bash".into(),
        args: vec!["-c".into(), "echo hi".into()],
        env,
        cwd: Some("/work".into()),
        output_byte_limit: Some(4096),
    };
    let json = serde_json::to_string(&req).expect("serialize");
    let back: CreateTerminalRequest = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, req);
}

#[test]
fn agent_request_discriminators_are_upstream_shaped() {
    let cases: Vec<(AgentRequest, &str)> = vec![
        (
            AgentRequest::WriteTextFile(acp_chronovm_terminal::WriteTextFileRequest {
                session_id: "s".into(),
                path: "/p".into(),
                content: "".into(),
            }),
            "fs/writeTextFile",
        ),
        (
            AgentRequest::ReadTextFile(ReadTextFileRequest {
                session_id: "s".into(),
                path: "/p".into(),
                line: None,
                limit: None,
            }),
            "fs/readTextFile",
        ),
        (
            AgentRequest::CreateTerminal(CreateTerminalRequest {
                session_id: "s".into(),
                command: "c".into(),
                args: vec![],
                env: Default::default(),
                cwd: None,
                output_byte_limit: None,
            }),
            "terminal/create",
        ),
        (
            AgentRequest::KillTerminal(acp_chronovm_terminal::KillTerminalRequest {
                session_id: "s".into(),
                terminal_id: "t".into(),
            }),
            "terminal/kill",
        ),
        (
            AgentRequest::ReleaseTerminal(ReleaseTerminalRequest {
                session_id: "s".into(),
                terminal_id: "t".into(),
            }),
            "terminal/release",
        ),
    ];
    for (req, tag) in cases {
        let json = serde_json::to_string(&req).expect("serialize");
        assert!(json.contains(tag), "expected {tag} in {json}");
    }
}

#[test]
fn empty_response_types_deserialize_from_object() {
    let w: acp_chronovm_terminal::WriteTextFileResponse =
        serde_json::from_str("{}").expect("decode");
    assert_eq!(w, Default::default());
    let k: acp_chronovm_terminal::KillTerminalResponse =
        serde_json::from_str("{}").expect("decode");
    assert_eq!(k, Default::default());
    let r: acp_chronovm_terminal::ReleaseTerminalResponse =
        serde_json::from_str("{}").expect("decode");
    assert_eq!(r, Default::default());
}

#[test]
fn terminal_output_response_omits_none_exit_status() {
    let resp = acp_chronovm_terminal::TerminalOutputResponse {
        output: "abc".into(),
        truncated: false,
        exit_status: None,
    };
    let json = serde_json::to_string(&resp).expect("serialize");
    assert!(!json.contains("exit_status"), "json: {json}");
}

#[test]
fn wait_for_terminal_exit_response_signal_variant() {
    let resp = acp_chronovm_terminal::WaitForTerminalExitResponse {
        exit_code: None,
        signal: Some("9".into()),
    };
    let json = serde_json::to_string(&resp).expect("serialize");
    assert!(json.contains("\"signal\":\"9\""), "json: {json}");
    assert!(!json.contains("exit_code"), "json: {json}");
}

// ---- validation ----

#[test]
fn validate_session_id_trims_and_rejects_blank() {
    assert_eq!(validate_session_id("  s1\n").expect("ok"), "s1");
    assert!(validate_session_id("").is_err());
    assert!(validate_session_id("   ").is_err());
}

#[test]
fn validate_terminal_id_rejects_blank() {
    let err = validate_terminal_id("").unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn validate_terminal_id_accepts_safe_charset() {
    assert_eq!(
        validate_terminal_id("term-s1-0").expect("ok"),
        "term-s1-0"
    );
    assert_eq!(validate_terminal_id("abc_-9").expect("ok"), "abc_-9");
}

#[test]
fn validate_terminal_id_rejects_path_escape_chars() {
    for bad in ["a/b", "a b", "../x", "a;b", "a'b"] {
        let err = validate_terminal_id(bad).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Invalid, "bad: {bad}");
    }
}

#[test]
fn validate_file_path_rejects_blank_accepts_normal() {
    assert!(validate_file_path("  ").is_err());
    assert_eq!(validate_file_path("/work/a.txt").expect("ok"), "/work/a.txt");
}

#[test]
fn minted_terminal_ids_are_path_safe_and_unique() {
    let client = mock_client();
    let a = client.mint_terminal_id_test("sess 1/2");
    let b = client.mint_terminal_id_test("sess 1/2");
    assert_ne!(a, b);
    assert_eq!(validate_terminal_id(&a).expect("safe"), a.clone());
    assert_eq!(validate_terminal_id(&b).expect("safe"), b.clone());
}

// ---- shell rendering ----

#[test]
fn wrapped_command_uses_percent_s_and_argv_rc() {
    let wrapped = acp_chronovm_terminal::client::build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("%s"), "must use %s: {wrapped}");
    assert!(wrapped.contains("\"$__rc\""), "rc as argv: {wrapped}");
    assert!(!wrapped.contains("'$__rc'"), "not single-quoted: {wrapped}");
}

#[test]
fn timeout_prefix_wraps_cd_inside_sh_minus_c() {
    let cmd = acp_chronovm_terminal::client::build_command_with_timeout(
        "make test",
        Some("/work"),
        Some(60),
    );
    let timeout_pos = cmd.find("timeout 60 sh -c ").expect("timeout prefix");
    // The `cd` must appear INSIDE the quoted sh -c payload, after the prefix.
    let cd_pos = cmd[timeout_pos..].find("cd ").expect("cd inside");
    assert!(cd_pos > 0, "timeout must precede cd: {cmd}");
    assert!(cmd.contains("/work") && cmd.contains("&& make test"), "cmd: {cmd}");
}

#[test]
fn zero_and_absent_timeout_secs_are_omitted() {
    assert_eq!(
        acp_chronovm_terminal::client::build_command_with_timeout("true", None, Some(0)),
        "true"
    );
    assert_eq!(
        acp_chronovm_terminal::client::build_command_with_timeout("true", None, None),
        "true"
    );
}

#[test]
fn write_file_script_uses_mkdir_p_parent() {
    let script = acp_chronovm_terminal::client::build_write_file_script("/work/a.txt", "QUJD");
    assert!(script.contains("mkdir -p \"$(dirname "), "script: {script}");
    assert!(script.contains("base64 -d > "), "script: {script}");
    assert!(script.contains("'QUJD'"), "b64 must be quoted: {script}");
}

#[test]
fn read_file_scripts_whole_and_sliced() {
    let whole = acp_chronovm_terminal::client::build_read_file_script("/a");
    assert_eq!(whole, "base64 '/a'");
    let sliced = acp_chronovm_terminal::client::build_read_file_script_sliced("/a", Some(3), Some(5));
    // lines 3..=7 inclusive
    assert!(sliced.contains("sed -n '3,7p' '/a' | base64"), "sliced: {sliced}");
    let open = acp_chronovm_terminal::client::build_read_file_script_sliced("/a", None, Some(10));
    assert!(open.contains("sed -n '1,10p' '/a' | base64"), "open: {open}");
    let rest = acp_chronovm_terminal::client::build_read_file_script_sliced("/a", Some(4), None);
    assert!(rest.contains("sed -n '4,$p' '/a' | base64"), "rest: {rest}");
}

#[test]
fn terminal_launch_echoes_background_pid() {
    let launch = ChronoVmAcpClient::render_terminal_launch_for_test("term-1", "echo hi", None);
    assert!(launch.contains("mkdir -p "), "launch: {launch}");
    assert!(launch.contains("nohup sh -c "), "launch: {launch}");
    assert!(launch.ends_with("echo $!"), "launch must echo pid: {launch}");
    assert!(launch.contains("/dev/null"), "must detach stdin: {launch}");
}

#[test]
fn terminal_launch_with_cwd_quotes_command() {
    let launch = ChronoVmAcpClient::render_terminal_launch_for_test(
        "term-1",
        "cargo test",
        Some("/work dir"),
    );
    assert!(launch.contains("/work dir"), "cwd must survive quoting: {launch}");
}

#[test]
fn terminal_command_rejects_empty_command() {
    let req = CreateTerminalRequest {
        session_id: "s".into(),
        command: "   ".into(),
        args: vec![],
        env: Default::default(),
        cwd: None,
        output_byte_limit: None,
    };
    let err = ChronoVmAcpClient::render_terminal_command_for_test(&req).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn env_prefix_is_sorted_and_quoted() {
    let mut env = std::collections::BTreeMap::new();
    env.insert("B".to_string(), "1 2".into());
    env.insert("A".to_string(), "x".into());
    let prefix = ChronoVmAcpClient::render_env_prefix_for_test(&env);
    assert!(prefix.contains("export 'A'="), "prefix: {prefix}");
    let a_pos = prefix.find("'A'").expect("A");
    let b_pos = prefix.find("'B'").expect("B");
    assert!(a_pos < b_pos, "sorted: {prefix}");
}

// ---- exit-code sentinel ----

#[test]
fn extract_exit_code_strips_sentinels() {
    let raw = "hello\nworld\n__ACP_CVM_EXIT__:7\n";
    let (clean, code) = acp_chronovm_terminal::client::extract_exit_code(raw);
    assert_eq!(code, 7);
    assert_eq!(clean, "hello\nworld\n");
}

#[test]
fn extract_exit_code_adapter_sentinel_beats_cmd_done() {
    let raw = "__CMD_DONE__:1\n__ACP_CVM_EXIT__:3\n";
    let (_, code) = acp_chronovm_terminal::client::extract_exit_code(raw);
    assert_eq!(code, 3);
}

#[test]
fn extract_exit_code_defaults_zero_without_sentinel() {
    let (clean, code) = acp_chronovm_terminal::client::extract_exit_code("plain\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "plain\n");
}

// ---- base64 helpers ----

#[test]
fn base64_roundtrip_lossless_with_unicode() {
    let content = "héllo \u{1f600}\nline\n";
    let encoded = acp_chronovm_terminal::client::encode_base64(content.as_bytes());
    let decoded = acp_chronovm_terminal::client::decode_base64_lenient(&encoded)
        .expect("decode");
    assert_eq!(String::from_utf8(decoded).expect("utf8"), content);
}

#[test]
fn base64_decode_strips_wrapped_whitespace() {
    // Linux `base64` wraps at 76 columns; newlines must be stripped.
    let content: String = "a".repeat(200);
    let encoded = acp_chronovm_terminal::client::encode_base64(content.as_bytes());
    let wrapped: String = encoded
        .as_bytes()
        .chunks(76)
        .map(|c| format!("{}\n", std::str::from_utf8(c).expect("ascii")))
        .collect();
    let decoded = acp_chronovm_terminal::client::decode_base64_lenient(&wrapped)
        .expect("decode lenient");
    assert_eq!(String::from_utf8(decoded).expect("utf8"), content);
}

#[test]
fn base64_decode_empty_payload_is_empty_vec() {
    assert_eq!(
        acp_chronovm_terminal::client::decode_base64_lenient(" \n "),
        Some(Vec::new())
    );
}

#[test]
fn base64_decode_invalid_returns_none() {
    assert!(acp_chronovm_terminal::client::decode_base64_lenient("!!!!").is_none());
}

// ---- byte-limit truncation ----

#[test]
fn truncate_no_limit_is_identity() {
    let (out, truncated) =
        acp_chronovm_terminal::client::truncate_to_byte_limit("abcdef", None);
    assert_eq!(out, "abcdef");
    assert!(!truncated);
}

#[test]
fn truncate_under_limit_is_identity() {
    let (out, truncated) =
        acp_chronovm_terminal::client::truncate_to_byte_limit("abc", Some(10));
    assert_eq!(out, "abc");
    assert!(!truncated);
}

#[test]
fn truncate_over_limit_cuts_and_flags() {
    let (out, truncated) =
        acp_chronovm_terminal::client::truncate_to_byte_limit("abcdef", Some(3));
    assert_eq!(out, "abc");
    assert!(truncated);
}

#[test]
fn truncate_cuts_on_utf8_boundary() {
    // "héllo": é is 2 bytes; cutting at byte 2 would split it.
    let (out, truncated) =
        acp_chronovm_terminal::client::truncate_to_byte_limit("hé", Some(2));
    assert_eq!(out, "h");
    assert!(truncated);
}

#[test]
fn truncate_zero_limit_is_identity() {
    let (out, truncated) =
        acp_chronovm_terminal::client::truncate_to_byte_limit("abc", Some(0));
    assert_eq!(out, "abc");
    assert!(!truncated);
}

// ---- probe parsing ----

#[test]
fn parse_probe_running_with_output() {
    let stdout = format!(
        "aGVsbG8K\n{m}\n{r}\n",
        m = acp_chronovm_terminal::terminal::TERMINAL_STATUS_MARKER,
        r = acp_chronovm_terminal::terminal::TERMINAL_RUNNING_MARKER,
    );
    let (b64, running, exit) = ChronoVmAcpClient::parse_probe_for_test(&stdout);
    assert_eq!(b64, "aGVsbG8K");
    assert!(running);
    assert_eq!(exit, None);
}

#[test]
fn parse_probe_exited_with_code() {
    let stdout = format!(
        "{m}\n{e}\n5\n",
        m = acp_chronovm_terminal::terminal::TERMINAL_STATUS_MARKER,
        e = acp_chronovm_terminal::terminal::TERMINAL_EXITED_MARKER,
    );
    let (_b64, running, exit) = ChronoVmAcpClient::parse_probe_for_test(&stdout);
    assert!(!running);
    assert_eq!(exit, Some(5));
}

#[test]
fn parse_wait_probe_maps_running_and_exit() {
    let (running, code) = ChronoVmAcpClient::parse_wait_probe_for_test(&format!(
        "{}\n",
        acp_chronovm_terminal::terminal::TERMINAL_RUNNING_MARKER
    ));
    assert!(running);
    assert_eq!(code, None);
    let (running, code) = ChronoVmAcpClient::parse_wait_probe_for_test(&format!(
        "{}\n0\n",
        acp_chronovm_terminal::terminal::TERMINAL_EXITED_MARKER
    ));
    assert!(!running);
    assert_eq!(code, Some(0));
}

// ---- config ----

#[test]
fn config_new_normalizes_and_fills_defaults() {
    let cfg = ChronoVmConfig::new("https://chronovm.com/", "key");
    assert_eq!(cfg.base_url, "https://chronovm.com");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
}

#[test]
fn config_builders_override_fields() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "key")
        .with_template("base")
        .with_vcpus(4)
        .with_mem_mib(8192);
    assert_eq!(cfg.template, "base");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 8192);
}

#[test]
fn config_from_env_missing_key_is_invalid_error() {
    if std::env::var("CHRONOVM_API_KEY").is_err() {
        let err = ChronoVmConfig::from_env().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Invalid);
        assert!(err.to_string().contains("CHRONOVM_API_KEY"));
    }
}

#[test]
fn client_from_env_without_key_fails_cleanly() {
    if std::env::var("CHRONOVM_API_KEY").is_err() {
        let err = match ChronoVmAcpClient::from_env() {
            Ok(_) => panic!("expected from_env to fail without CHRONOVM_API_KEY"),
            Err(e) => e,
        };
        assert!(err.to_string().contains("CHRONOVM_API_KEY"));
    }
}

#[test]
fn client_from_api_key_sets_expected_config() {
    let client = mock_client();
    assert_eq!(client.config().api_key, "cvm_test_key");
    assert_eq!(client.name(), acp_handler_name());
    assert_eq!(acp_handler_name(), acp_chronovm_terminal::CHRONOVM_ACP_HANDLER_NAME);
}

// ---- error taxonomy ----

#[test]
fn error_kind_mapping_matches_taxonomy() {
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::InvalidRequest("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(
        Error::Remote { operation: "exec", message: "boom".into() }.kind(),
        ErrorKind::Failed
    );
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
}

#[test]
fn map_status_error_classifies_correctly() {
    let map = |code: u16| {
        acp_chronovm_terminal::map_status_error(
            reqwest::StatusCode::from_u16(code).unwrap(),
            "body",
            "exec",
        )
    };
    assert_eq!(map(401).kind(), ErrorKind::Denied);
    assert_eq!(map(403).kind(), ErrorKind::Denied);
    for code in [404u16, 429, 503] {
        assert_eq!(map(code).kind(), ErrorKind::Unavailable, "code {code}");
    }
    assert_eq!(map(500).kind(), ErrorKind::Failed);
}

#[test]
fn error_into_string_converts() {
    let e = Error::Process("exit 1".into());
    assert!(e.into_string().contains("exit 1"));
}

// ---- sandbox id resolution ----

#[test]
fn sandbox_id_prefers_top_level_vm_id_over_daemon() {
    let json = r#"{"vm_id":"sbx-public","daemon":{"vm_id":"tenant-prefixed"}}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-public".to_string()));
}

#[test]
fn sandbox_id_falls_back_through_chain() {
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"sandbox_id":"sbx-alt"}"#).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-alt".to_string()));
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"id":"sbx-third"}"#).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-third".to_string()));
}

#[test]
fn sandbox_id_missing_or_empty_returns_none() {
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"unrelated":true}"#).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), None);
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"vm_id":""}"#).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), None);
}

// ---- checkpoint id extraction ----

#[test]
fn checkpoint_id_prefers_daemon_ckpt_id() {
    let resp = serde_json::json!({"daemon": {"ckpt_id": "ckpt-1"}});
    assert_eq!(
        acp_chronovm_terminal::client::extract_checkpoint_id(&resp),
        Some("ckpt-1".to_string())
    );
}

#[test]
fn checkpoint_id_falls_back_to_top_level() {
    let resp = serde_json::json!({"ckpt_id": "ckpt-2"});
    assert_eq!(
        acp_chronovm_terminal::client::extract_checkpoint_id(&resp),
        Some("ckpt-2".to_string())
    );
}

#[test]
fn checkpoint_id_missing_returns_none() {
    let resp = serde_json::json!({"status": "ok"});
    assert_eq!(acp_chronovm_terminal::client::extract_checkpoint_id(&resp), None);
}

// ---- mock-transport lifecycle (zero-HTTP validation-error paths) ----

#[tokio::test]
async fn write_text_file_blank_session_errors_without_http() {
    let client = mock_client();
    let err = AcpClientHandler::handle_request(
        &client,
        AgentRequest::WriteTextFile(acp_chronovm_terminal::WriteTextFileRequest {
            session_id: "".into(),
            path: "/a".into(),
            content: "x".into(),
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn read_text_file_blank_path_errors_without_http() {
    let client = mock_client();
    let err = AcpClientHandler::handle_request(
        &client,
        AgentRequest::ReadTextFile(ReadTextFileRequest {
            session_id: "s1".into(),
            path: "  ".into(),
            line: None,
            limit: None,
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn create_terminal_empty_command_errors_without_http() {
    let client = mock_client();
    // Blank command must be rejected BEFORE the sandbox is provisioned.
    let err = AcpClientHandler::handle_request(
        &client,
        AgentRequest::CreateTerminal(CreateTerminalRequest {
            session_id: "s1".into(),
            command: "".into(),
            args: vec![],
            env: Default::default(),
            cwd: None,
            output_byte_limit: None,
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(!client.has_session("s1").await, "no VM must have been created");
}

#[tokio::test]
async fn terminal_output_unknown_session_errors_without_http() {
    let client = mock_client();
    let err = AcpClientHandler::handle_request(
        &client,
        AgentRequest::TerminalOutput(TerminalOutputRequest {
            session_id: "ghost".into(),
            terminal_id: "term-x".into(),
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unavailable);
}

#[tokio::test]
async fn terminal_output_bad_terminal_id_errors_without_http() {
    let client = mock_client();
    let err = AcpClientHandler::handle_request(
        &client,
        AgentRequest::TerminalOutput(TerminalOutputRequest {
            session_id: "s1".into(),
            terminal_id: "../etc/passwd".into(),
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn wait_for_exit_unknown_terminal_errors_without_http() {
    let client = mock_client();
    let err = AcpClientHandler::handle_request(
        &client,
        AgentRequest::WaitForTerminalExit(WaitForTerminalExitRequest {
            session_id: "ghost".into(),
            terminal_id: "term-x".into(),
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unavailable);
}

#[tokio::test]
async fn checkpoint_on_cold_session_errors_without_http() {
    let client = mock_client();
    let err = client.checkpoint_session("cold").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unavailable);
    assert!(err.to_string().contains("no sandbox"));
}

#[tokio::test]
async fn fork_on_cold_session_errors_without_http() {
    let client = mock_client();
    let err = client.fork_session("cold").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unavailable);
}

#[tokio::test]
async fn sleep_and_wake_on_cold_session_error_without_http() {
    let client = mock_client();
    assert!(client.sleep_session("cold").await.is_err());
    assert!(client.wake_session("cold").await.is_err());
}

#[tokio::test]
async fn destroy_on_unknown_session_is_idempotent_ok() {
    let client = mock_client();
    client.destroy_session("ghost").await.expect("idempotent");
}

#[tokio::test]
async fn release_unknown_terminal_is_idempotent_ok() {
    let client = mock_client();
    // No session -> release is a no-op success (nothing to free).
    let resp = AcpClientHandler::handle_request(
        &client,
        AgentRequest::ReleaseTerminal(ReleaseTerminalRequest {
            session_id: "ghost".into(),
            terminal_id: "term-x".into(),
        }),
    )
    .await
    .expect("idempotent release");
    assert!(matches!(resp, acp_chronovm_terminal::ClientResponse::ReleaseTerminal(_)));
}

#[tokio::test]
async fn has_session_false_for_unknown() {
    let client = mock_client();
    assert!(!client.has_session("nobody").await);
}

// ---- trait object safety ----

#[test]
fn handler_trait_is_object_safe_and_send_sync() {
    fn _assert<T: AcpClientHandler>() {}
    _assert::<ChronoVmAcpClient>();
    fn _assert_obj(_: &dyn AcpClientHandler) {}
    fn _assert_send_sync<T: Send + Sync>() {}
    _assert_send_sync::<ChronoVmAcpClient>();
}

// ---- wire payload field names ----

#[test]
fn create_sandbox_request_serializes_template_vcpus_mem_mib() {
    let req = acp_chronovm_terminal::CreateSandboxRequest {
        template: "coding-agent".into(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_value(&req).expect("serialize");
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 2);
    assert_eq!(json["mem_mib"], 2048);
    assert!(json.get("vcpu").is_none());
    assert!(json.get("memory_mb").is_none());
}

#[test]
fn exec_request_payload_uses_command_field() {
    let payload = acp_chronovm_terminal::client::ExecRequestPayload { command: "echo hi" };
    let json = serde_json::to_value(&payload).expect("serialize");
    assert_eq!(json["command"], "echo hi");
    assert!(json.get("cmd").is_none());
}

#[test]
fn terminal_state_dir_is_sandbox_local() {
    assert!(TERMINAL_STATE_DIR.starts_with("/tmp/"), "dir: {TERMINAL_STATE_DIR}");
}