//! Comprehensive unit tests for the Rust Anything ChronoVM harness.

use std::collections::HashSet;

use rust_anything_chronovm_harness::*;

fn run(label: &str, exit_code: i32, stdout: &str, stderr: &str) -> BranchRun {
    BranchRun::new(label, format!("sandbox-{label}"), exit_code, stdout, stderr)
}

// ---- ReplayInput tests ----

#[test]
fn replay_input_new_stores_fields() {
    let input = ReplayInput::new("case-a", b"stdin", ["one", "two"]);
    assert_eq!(input.case_id, "case-a");
    assert_eq!(input.stdin_bytes, b"stdin");
    assert_eq!(input.args, vec!["one".to_string(), "two".to_string()]);
}

#[test]
fn replay_input_validate_accepts_nonblank_case() {
    let input = ReplayInput::new("case-a", vec![1u8, 2, 3], Vec::<String>::new());
    assert!(input.validate().is_ok());
}

#[test]
fn replay_input_validate_rejects_empty_case() {
    let input = ReplayInput::new("", vec![0u8], Vec::<String>::new());
    match input.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("case_id")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn replay_input_validate_rejects_whitespace_case() {
    let input = ReplayInput::new("   ", vec![0u8], Vec::<String>::new());
    assert!(input.validate().is_err());
}

#[test]
fn replay_input_allows_empty_stdin_and_args() {
    let input = ReplayInput {
        case_id: "empty".to_string(),
        stdin_bytes: Vec::new(),
        args: Vec::new(),
    };
    assert!(input.validate().is_ok());
    assert!(input.stdin_bytes.is_empty());
    assert!(input.args.is_empty());
}

#[test]
fn replay_input_clone_eq_hash() {
    let input = ReplayInput::new("case", b"abc", ["x"]);
    let cloned = input.clone();
    assert_eq!(input, cloned);
    let mut set = HashSet::new();
    set.insert(input);
    set.insert(cloned);
    assert_eq!(set.len(), 1);
}

#[test]
fn replay_input_serialization_roundtrip() {
    let input = ReplayInput::new("case-json", b"\x00\xff", ["a", "b"]);
    let json = serde_json::to_string(&input).expect("serialize");
    let decoded: ReplayInput = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, input);
}

#[test]
fn replay_input_deserialize_explicit() {
    let json = r#"{"case_id":"c","stdin_bytes":[1,2,3],"args":["x"]}"#;
    let input: ReplayInput = serde_json::from_str(json).expect("deserialize");
    assert_eq!(input.stdin_bytes, vec![1, 2, 3]);
}

// ---- BranchRun tests ----

#[test]
fn branch_run_new_stores_fields() {
    let run = run("original", 0, "out", "err");
    assert_eq!(run.label, "original");
    assert_eq!(run.sandbox_id, "sandbox-original");
    assert_eq!(run.exit_code, 0);
    assert_eq!(run.stdout, "out");
    assert_eq!(run.stderr, "err");
}

#[test]
fn branch_run_is_success() {
    assert!(run("ok", 0, "", "").is_success());
    assert!(!run("fail", 1, "", "").is_success());
    assert!(!run("signal", 137, "", "").is_success());
}

#[test]
fn branch_run_clone_eq_hash() {
    let a = run("x", 0, "a", "b");
    let b = a.clone();
    assert_eq!(a, b);
    let mut set = HashSet::new();
    set.insert(a);
    set.insert(b);
    assert_eq!(set.len(), 1);
}

#[test]
fn branch_run_serialization_roundtrip() {
    let a = run("rust_port", 42, "hello\n", "warn\n");
    let json = serde_json::to_string(&a).expect("serialize");
    let decoded: BranchRun = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, a);
    assert!(json.contains("rust_port"));
    assert!(json.contains("42"));
}

// ---- ParityVerdict tests ----

#[test]
fn parity_verdict_exact_match_helper() {
    assert!(ParityVerdict::ExactMatch.is_exact_match());
    assert!(!ParityVerdict::ExitCodeMismatch { original: 0, port: 1 }.is_exact_match());
}

#[test]
fn parity_verdict_exit_mismatch_helper() {
    let verdict = ParityVerdict::ExitCodeMismatch { original: 1, port: 2 };
    assert!(!verdict.is_exact_match());
}

#[test]
fn parity_verdict_stdout_mismatch_helper() {
    let verdict = ParityVerdict::StdoutMismatch {
        original: "a".to_string(),
        port: "b".to_string(),
    };
    assert!(!verdict.is_exact_match());
}

#[test]
fn parity_verdict_stderr_mismatch_helper() {
    let verdict = ParityVerdict::StderrMismatch {
        original: "a".to_string(),
        port: "b".to_string(),
    };
    assert!(!verdict.is_exact_match());
}

#[test]
fn parity_verdict_serde_tag_exact() {
    let json = serde_json::to_string(&ParityVerdict::ExactMatch).expect("serialize");
    assert!(json.contains("\"kind\":\"exact_match\""));
    let decoded: ParityVerdict = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, ParityVerdict::ExactMatch);
}

#[test]
fn parity_verdict_serde_tag_exit_mismatch() {
    let verdict = ParityVerdict::ExitCodeMismatch { original: 0, port: 1 };
    let json = serde_json::to_string(&verdict).expect("serialize");
    assert!(json.contains("\"kind\":\"exit_code_mismatch\""));
    let decoded: ParityVerdict = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, verdict);
}

#[test]
fn parity_verdict_serde_tag_stdout_mismatch() {
    let verdict = ParityVerdict::StdoutMismatch {
        original: "o".to_string(),
        port: "p".to_string(),
    };
    let json = serde_json::to_string(&verdict).expect("serialize");
    assert!(json.contains("\"kind\":\"stdout_mismatch\""));
    let decoded: ParityVerdict = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, verdict);
}

#[test]
fn parity_verdict_serde_tag_stderr_mismatch() {
    let verdict = ParityVerdict::StderrMismatch {
        original: "o".to_string(),
        port: "p".to_string(),
    };
    let json = serde_json::to_string(&verdict).expect("serialize");
    assert!(json.contains("\"kind\":\"stderr_mismatch\""));
    let decoded: ParityVerdict = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, verdict);
}

#[test]
fn parity_verdict_clone_eq_hash() {
    let a = ParityVerdict::StdoutMismatch {
        original: "a".to_string(),
        port: "b".to_string(),
    };
    let b = a.clone();
    assert_eq!(a, b);
    let mut set = HashSet::new();
    set.insert(a);
    set.insert(b);
    assert_eq!(set.len(), 1);
}

// ---- compare_runs tests ----

#[test]
fn compare_runs_exact_match() {
    let original = run("original", 0, "same\n", "warn\n");
    let port = run("rust_port", 0, "same\n", "warn\n");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert_eq!(report.verdict, ParityVerdict::ExactMatch);
    assert!(report.is_match());
}

#[test]
fn compare_runs_exact_match_including_empty_streams() {
    let original = run("original", 7, "", "");
    let port = run("rust_port", 7, "", "");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert!(report.is_match());
}

#[test]
fn compare_runs_exit_code_mismatch() {
    let original = run("original", 0, "same", "same");
    let port = run("rust_port", 1, "same", "same");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert_eq!(
        report.verdict,
        ParityVerdict::ExitCodeMismatch { original: 0, port: 1 }
    );
    assert!(!report.is_match());
}

#[test]
fn compare_runs_exit_code_mismatch_takes_precedence_over_stdout() {
    let original = run("original", 0, "a", "same");
    let port = run("rust_port", 1, "b", "same");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert!(matches!(report.verdict, ParityVerdict::ExitCodeMismatch { .. }));
}

#[test]
fn compare_runs_stdout_mismatch() {
    let original = run("original", 0, "original\n", "same");
    let port = run("rust_port", 0, "rust\n", "same");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert_eq!(
        report.verdict,
        ParityVerdict::StdoutMismatch {
            original: "original\n".to_string(),
            port: "rust\n".to_string(),
        }
    );
}

#[test]
fn compare_runs_stdout_mismatch_detects_one_byte_difference() {
    let original = run("original", 0, "abc", "");
    let port = run("rust_port", 0, "abd", "");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert!(matches!(report.verdict, ParityVerdict::StdoutMismatch { .. }));
}

#[test]
fn compare_runs_stdout_mismatch_detects_trailing_newline() {
    let original = run("original", 0, "abc\n", "");
    let port = run("rust_port", 0, "abc", "");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert!(matches!(report.verdict, ParityVerdict::StdoutMismatch { .. }));
}

#[test]
fn compare_runs_stderr_mismatch() {
    let original = run("original", 0, "same", "original");
    let port = run("rust_port", 0, "same", "rust");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert_eq!(
        report.verdict,
        ParityVerdict::StderrMismatch {
            original: "original".to_string(),
            port: "rust".to_string(),
        }
    );
}

#[test]
fn compare_runs_stderr_mismatch_takes_precedence_after_stdout_match() {
    let original = run("original", 0, "same", "a");
    let port = run("rust_port", 0, "same", "b");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert!(matches!(report.verdict, ParityVerdict::StderrMismatch { .. }));
}

#[test]
fn compare_runs_preserves_case_id_and_runs() {
    let original = run("original", 0, "x", "y");
    let port = run("rust_port", 0, "x", "y");
    let report = DifferentialReport::compare_runs("case-42", original.clone(), port.clone());
    assert_eq!(report.case_id, "case-42");
    assert_eq!(report.original, original);
    assert_eq!(report.rust_port, port);
}

#[test]
fn compare_runs_handles_binary_like_stdout() {
    let original = run("original", 0, "\u{0}\u{1}\u{ff}", "");
    let port = run("rust_port", 0, "\u{0}\u{1}\u{fe}", "");
    let report = DifferentialReport::compare_runs("case", original, port);
    assert!(matches!(report.verdict, ParityVerdict::StdoutMismatch { .. }));
}

// ---- DifferentialReport serde tests ----

#[test]
fn differential_report_serialization_roundtrip_exact() {
    let report = DifferentialReport::compare_runs(
        "case",
        run("original", 0, "out", "err"),
        run("rust_port", 0, "out", "err"),
    );
    let json = serde_json::to_string(&report).expect("serialize");
    let decoded: DifferentialReport = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, report);
    assert!(report.is_match());
}

#[test]
fn differential_report_serialization_roundtrip_mismatch() {
    let report = DifferentialReport::compare_runs(
        "case",
        run("original", 0, "a", ""),
        run("rust_port", 0, "b", ""),
    );
    let json = serde_json::to_string(&report).expect("serialize");
    let decoded: DifferentialReport = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, report);
    assert!(!report.is_match());
}

#[test]
fn differential_report_deserialize_explicit() {
    let json = r#"{
      "case_id": "c",
      "original": {"label":"original","sandbox_id":"s1","exit_code":0,"stdout":"a","stderr":""},
      "rust_port": {"label":"rust_port","sandbox_id":"s2","exit_code":1,"stdout":"a","stderr":""},
      "verdict": {"kind":"exit_code_mismatch","original":0,"port":1}
    }"#;
    let report: DifferentialReport = serde_json::from_str(json).expect("deserialize");
    assert_eq!(report.verdict, ParityVerdict::ExitCodeMismatch { original: 0, port: 1 });
}

#[test]
fn differential_report_clone_eq_hash() {
    let report = DifferentialReport::compare_runs(
        "case",
        run("original", 0, "", ""),
        run("rust_port", 0, "", ""),
    );
    let cloned = report.clone();
    assert_eq!(report, cloned);
    let mut set = HashSet::new();
    set.insert(report);
    set.insert(cloned);
    assert_eq!(set.len(), 1);
}

// ---- Client framing tests ----

#[test]
fn exit_sentinel_prefix_is_rust_anything_specific() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__RUSTANY_CVM_EXIT__:");
}

#[test]
fn shell_quote_simple() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn shell_quote_with_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn shell_quote_with_spaces() {
    assert_eq!(shell_quote("hello world"), "'hello world'");
}

#[test]
fn build_wrapped_command_uses_rust_anything_sentinel() {
    let wrapped = build_wrapped_command("echo test");
    assert!(wrapped.contains("echo test"));
    assert!(wrapped.contains("__RUSTANY_CVM_EXIT__"));
    assert!(wrapped.contains("__rc=$?"));
}

#[test]
fn build_command_with_timeout_no_cwd_no_timeout() {
    assert_eq!(build_command_with_timeout("echo test", None, None), "echo test");
}

#[test]
fn build_command_with_timeout_cwd() {
    let cmd = build_command_with_timeout("echo test", Some("/workspace"), None);
    assert!(cmd.contains("cd '/workspace' && echo test"));
}

#[test]
fn build_command_with_timeout_secs() {
    let cmd = build_command_with_timeout("echo test", None, Some(30));
    assert!(cmd.contains("timeout 30"));
    assert!(cmd.contains("echo test"));
}

#[test]
fn extract_exit_code_clean() {
    let raw = "hello\n__RUSTANY_CVM_EXIT__:0\nworld\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert!(!clean.contains("__RUSTANY_CVM_EXIT__"));
    assert!(clean.contains("hello"));
    assert!(clean.contains("world"));
}

#[test]
fn extract_exit_code_sentinel() {
    let (clean, code) = extract_exit_code("__RUSTANY_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert!(clean.is_empty());
}

#[test]
fn extract_exit_code_cmd_done() {
    let (_, code) = extract_exit_code("__CMD_DONE__:7\n");
    assert_eq!(code, 7);
}

#[test]
fn extract_exit_code_rust_sentinel_wins() {
    let (_, code) = extract_exit_code("out\n__RUSTANY_CVM_EXIT__:1\n__CMD_DONE__:2\n");
    assert_eq!(code, 1);
}

#[test]
fn extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("plain output\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "plain output\n");
}

#[test]
fn extract_exit_code_invalid_sentinel_defaults_zero() {
    let (_, code) = extract_exit_code("__RUSTANY_CVM_EXIT__:abc\n");
    assert_eq!(code, 0);
}

// ---- Base64 tests ----

#[test]
fn encode_decode_base64_roundtrip() {
    let data = b"hello world\x00\xff";
    let encoded = encode_base64(data);
    let decoded = decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, data);
}

#[test]
fn decode_base64_lenient_empty() {
    assert_eq!(decode_base64_lenient("").expect("decode"), Vec::<u8>::new());
}

#[test]
fn decode_base64_lenient_with_whitespace() {
    let decoded = decode_base64_lenient("aGVs\n bG8=").expect("decode");
    assert_eq!(decoded, b"hello");
}

#[test]
fn decode_base64_invalid() {
    assert!(decode_base64_lenient("not-valid-base64!!!").is_none());
}

#[test]
fn write_file_script_builds_decode_pipeline() {
    let script = build_write_file_script("/workspace/file.txt", "aGVsbG8=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
    assert!(script.contains("/workspace/file.txt"));
}

#[test]
fn read_file_script_uses_base64() {
    let script = build_read_file_script("/workspace/file.txt");
    assert!(script.contains("base64"));
    assert!(script.contains("/workspace/file.txt"));
}

#[test]
fn mkdir_script_targets_path() {
    let script = build_mkdir_script("/workspace");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("/workspace"));
}

// ---- DaemonExec / ExecResponse parsing tests ----

#[test]
fn daemon_exec_clean_stdout_preferred() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"stdout":"top","daemon":{"clean_stdout":"clean","stdout":"fallback","exit_code":3}}"#,
    )
    .expect("deserialize");
    assert_eq!(resp.raw_stdout(), "clean");
    assert_eq!(resp.daemon_exit_code(), 3);
}

#[test]
fn daemon_exec_stdout_fallback() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"daemon":{"stdout":"fallback","exit_code":4}}"#).expect("deserialize");
    assert_eq!(resp.raw_stdout(), "fallback");
    assert_eq!(resp.daemon_exit_code(), 4);
}

#[test]
fn daemon_exec_stderr_fallback() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"stderr":"top","daemon":{"stderr":"daemon"}}"#).expect("deserialize");
    assert_eq!(resp.raw_stderr(), "daemon");
}

#[test]
fn exec_response_into_outcome_strips_sentinel() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"stdout":"out\n__RUSTANY_CVM_EXIT__:9\n","stderr":"err","exit_code":0}"#,
    )
    .expect("deserialize");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 9);
    assert_eq!(outcome.stdout, "out\n");
    assert_eq!(outcome.stderr, "err");
}

#[test]
fn exec_response_into_outcome_uses_daemon_exit_when_no_sentinel() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"stdout":"out","daemon":{"exit_code":5}}"#).expect("deserialize");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 5);
}

#[test]
fn exec_response_missing_fields_defaults() {
    let resp: ExecResponse = serde_json::from_str("{}").expect("deserialize");
    let outcome = resp.into_outcome();
    assert_eq!(outcome, ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    });
}

#[test]
fn create_sandbox_response_extract_top_level_priority() {
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"vm_id":"top","sandbox_id":"second","id":"third"}"#).expect("deserialize");
    assert_eq!(resp.extract_sandbox_id(), Some("top".to_string()));
}

#[test]
fn create_sandbox_response_extract_daemon_fallback() {
    let resp: CreateSandboxResponse =
        serde_json::from_str(r#"{"daemon":{"vm_id":"daemon-id"}}"#).expect("deserialize");
    assert_eq!(resp.extract_sandbox_id(), Some("daemon-id".to_string()));
}

#[test]
fn create_sandbox_request_serialization() {
    let req = CreateSandboxRequest {
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_value(&req).expect("serialize");
    assert_eq!(json["template"], "coding-agent");
}

#[test]
fn extract_checkpoint_id_from_daemon() {
    let resp = serde_json::json!({"daemon":{"ckpt_id":"ckpt-123"}});
    assert_eq!(extract_checkpoint_id(&resp), Some("ckpt-123".to_string()));
}

#[test]
fn extract_checkpoint_id_fallback() {
    let resp = serde_json::json!({"checkpoint_id":"ckpt-456"});
    assert_eq!(extract_checkpoint_id(&resp), Some("ckpt-456".to_string()));
}

#[test]
fn extract_checkpoint_id_missing() {
    let resp = serde_json::json!({});
    assert_eq!(extract_checkpoint_id(&resp), None);
}

// ---- Config tests ----

#[test]
fn chrono_vm_config_new_defaults() {
    let cfg = ChronoVmConfig::new("https://api.example.com/", "key123");
    assert_eq!(cfg.base_url, "https://api.example.com");
    assert_eq!(cfg.api_key, "key123");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.template, "coding-agent");
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(cfg.workspace_dir, DEFAULT_WORKSPACE_DIR);
}

#[test]
fn chrono_vm_config_with_template() {
    let cfg = ChronoVmConfig::new("https://example.com", "key").with_template("custom");
    assert_eq!(cfg.template, "custom");
}

#[test]
fn chrono_vm_config_with_vcpus() {
    let cfg = ChronoVmConfig::new("https://example.com", "key").with_vcpus(8);
    assert_eq!(cfg.vcpus, 8);
}

#[test]
fn chrono_vm_config_with_mem_mib() {
    let cfg = ChronoVmConfig::new("https://example.com", "key").with_mem_mib(8192);
    assert_eq!(cfg.mem_mib, 8192);
}

#[test]
fn chrono_vm_config_with_workspace_dir() {
    let cfg = ChronoVmConfig::new("https://example.com", "key").with_workspace_dir("/custom");
    assert_eq!(cfg.workspace_dir, "/custom");
}

#[test]
fn config_helper_functions() {
    assert_eq!(config_template(), "coding-agent");
    assert_eq!(default_vcpus(), DEFAULT_VCPUS);
    assert_eq!(default_mem_mib(), DEFAULT_MEM_MIB);
    let cfg = config_from("https://example.com/", "key");
    assert_eq!(cfg.base_url, "https://example.com");
}

#[test]
fn chrono_vm_config_from_lookup_filters_blank() {
    assert_eq!(ChronoVmConfig::from_lookup("DEFINITELY_NOT_SET_RUSTANY"), None);
}

// ---- Error mapping tests ----

#[test]
fn map_status_error_401_denied() {
    match map_status_error(reqwest::StatusCode::UNAUTHORIZED, "no", "op") {
        Error::Denied(msg) => assert!(msg.contains("401")),
        other => panic!("expected Denied, got {other:?}"),
    }
}

#[test]
fn map_status_error_403_denied() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::FORBIDDEN, "no", "op"),
        Error::Denied(_)
    ));
}

#[test]
fn map_status_error_404_unavailable() {
    match map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "op") {
        Error::Unavailable(msg) => assert!(msg.contains("404")),
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

#[test]
fn map_status_error_409_invalid() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::CONFLICT, "conflict", "op"),
        Error::Invalid(_)
    ));
}

#[test]
fn map_status_error_429_unavailable() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "slow", "op"),
        Error::Unavailable(_)
    ));
}

#[test]
fn map_status_error_503_unavailable() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "down", "op"),
        Error::Unavailable(_)
    ));
}

#[test]
fn map_status_error_500_http() {
    match map_status_error(reqwest::StatusCode::INTERNAL_SERVER_ERROR, "boom", "test_op") {
        Error::Http { operation, message } => {
            assert_eq!(operation, "test_op");
            assert!(message.contains("500"));
        }
        other => panic!("expected Http, got {other:?}"),
    }
}

#[test]
fn error_kind_classification() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Unsupported("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::CleanupUnconfirmed("x".into()).kind(), ErrorKind::CleanupUnconfirmed);
    assert_eq!(
        Error::Http { operation: "op", message: "m".into() }.kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Decode { operation: "op", message: "m".into() }.kind(),
        ErrorKind::Failed
    );
}

#[test]
fn error_display_messages() {
    assert!(format!("{}", Error::Invalid("bad".into())).contains("bad"));
    assert!(format!("{}", Error::MissingApiKey).contains("API key"));
    assert!(format!("{}", Error::Process("cmd".into())).contains("cmd"));
}

#[test]
fn error_kind_display() {
    assert_eq!(format!("{}", ErrorKind::Invalid), "invalid");
    assert_eq!(format!("{}", ErrorKind::Failed), "failed");
    assert_eq!(format!("{}", ErrorKind::Timeout), "timeout");
    assert_eq!(format!("{}", ErrorKind::CleanupUnconfirmed), "cleanup_unconfirmed");
}

#[test]
fn from_serde_json_error_maps_to_decode() {
    let json_err = serde_json::from_str::<String>("invalid").expect_err("parse");
    let err: Error = json_err.into();
    match err {
        Error::Decode { operation, .. } => assert_eq!(operation, "json"),
        other => panic!("expected Decode, got {other:?}"),
    }
}

#[test]
fn is_timeout_exit_values() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---- Harness helper tests ----

#[test]
fn quote_args_joins_shell_quoted_args() {
    let args = vec!["a".to_string(), "b c".to_string()];
    assert_eq!(quote_args(&args), "'a' 'b c'");
}

#[test]
fn harness_engine_config_template_is_coding_agent() {
    let harness = ChronoVmRustAnythingHarness::from_api_key("key").expect("engine");
    assert_eq!(harness.engine().config().template, "coding-agent");
}

#[test]
fn harness_base_sandbox_id_uses_workspace_dir() {
    let harness = ChronoVmRustAnythingHarness::from_api_key("key").expect("engine");
    assert_eq!(harness.engine().config().workspace_dir, "/workspace");
}

#[test]
fn trait_object_is_send_sync() {
    fn assert_send_sync<T: Send + Sync + ?Sized>() {}
    assert_send_sync::<ChronoVmRustAnythingHarness>();
    assert_send_sync::<dyn RustAnythingHarness>();
    assert_send_sync::<ArcDynHarness>();
}

struct ArcDynHarness;

#[async_trait::async_trait]
impl RustAnythingHarness for ArcDynHarness {
    async fn prepare_base(&self, _base_name: &str) -> Result<String, Error> {
        Ok("sandbox".to_string())
    }
    async fn upload_fixture(&self, _base_name: &str, _path: &str, _bytes: &[u8]) -> Result<(), Error> {
        Ok(())
    }
    async fn download_fixture(&self, _base_name: &str, _path: &str) -> Result<Vec<u8>, Error> {
        Ok(Vec::new())
    }
    async fn snapshot_base(&self, _base_name: &str) -> Result<String, Error> {
        Ok("ckpt".to_string())
    }
    async fn run_differential_pair(
        &self,
        _base_ckpt: &str,
        case_id: &str,
        _original_cmd: &str,
        _rust_port_cmd: &str,
    ) -> Result<DifferentialReport, Error> {
        Ok(DifferentialReport::compare_runs(
            case_id,
            run("original", 0, "", ""),
            run("rust_port", 0, "", ""),
        ))
    }
    async fn sleep_base(&self, _base_name: &str) -> Result<(), Error> {
        Ok(())
    }
    async fn wake_base(&self, _base_name: &str) -> Result<(), Error> {
        Ok(())
    }
    async fn destroy_base(&self, _base_name: &str) -> Result<(), Error> {
        Ok(())
    }
}