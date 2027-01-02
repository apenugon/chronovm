//! Unit tests for the Obscura ChronoVM runner crate.

use obscura_chronovm_runner::*;

// ---- SsrfPolicy validation tests (20+ tests) ----

#[test]
fn test_ssrf_strict_public_allows_example_com() {
    let policy = SsrfPolicy::StrictPublicOnly;
    assert!(policy.validate_target_url("https://example.com").is_ok());
}

#[test]
fn test_ssrf_strict_public_allows_public_ip() {
    let policy = SsrfPolicy::StrictPublicOnly;
    assert!(policy
        .validate_target_url("http://8.8.8.8/path")
        .is_ok());
}

#[test]
fn test_ssrf_strict_public_rejects_file_scheme() {
    let policy = SsrfPolicy::StrictPublicOnly;
    let result = policy.validate_target_url("file:///etc/passwd");
    assert!(result.is_err());
    if let Err(Error::Policy(msg)) = result {
        assert!(msg.contains("file://"));
    } else {
        panic!("expected Policy error");
    }
}

#[test]
fn test_ssrf_strict_public_rejects_localhost() {
    let policy = SsrfPolicy::StrictPublicOnly;
    let result = policy.validate_target_url("http://localhost:8080");
    assert!(result.is_err());
    if let Err(Error::Policy(msg)) = result {
        assert!(msg.contains("loopback"));
    } else {
        panic!("expected Policy error");
    }
}

#[test]
fn test_ssrf_strict_public_rejects_127_0_0_1() {
    let policy = SsrfPolicy::StrictPublicOnly;
    let result = policy.validate_target_url("http://127.0.0.1:3000");
    assert!(result.is_err());
}

#[test]
fn test_ssrf_strict_public_rejects_link_local_metadata() {
    let policy = SsrfPolicy::StrictPublicOnly;
    let result = policy.validate_target_url("http://169.254.169.254/latest/meta-data/");
    assert!(result.is_err());
    if let Err(Error::Policy(msg)) = result {
        assert!(msg.contains("169.254"));
    } else {
        panic!("expected Policy error");
    }
}

#[test]
fn test_ssrf_strict_public_rejects_rfc1918_10_dot_x() {
    let policy = SsrfPolicy::StrictPublicOnly;
    let result = policy.validate_target_url("http://10.0.0.1/");
    assert!(result.is_err());
    if let Err(Error::Policy(msg)) = result {
        assert!(msg.contains("RFC1918"));
    } else {
        panic!("expected Policy error");
    }
}

#[test]
fn test_ssrf_strict_public_rejects_rfc1918_192_168_dot_x() {
    let policy = SsrfPolicy::StrictPublicOnly;
    let result = policy.validate_target_url("http://192.168.1.1/admin");
    assert!(result.is_err());
}

#[test]
fn test_ssrf_strict_public_rejects_rfc1918_172_16_x() {
    let policy = SsrfPolicy::StrictPublicOnly;
    let result = policy.validate_target_url("http://172.16.0.1/");
    assert!(result.is_err());
}

#[test]
fn test_ssrf_strict_public_rejects_empty_url() {
    let policy = SsrfPolicy::StrictPublicOnly;
    let result = policy.validate_target_url("");
    assert!(result.is_err());
    if let Err(Error::Policy(msg)) = result {
        assert!(msg.contains("empty"));
    } else {
        panic!("expected Policy error");
    }
}

#[test]
fn test_ssrf_allow_loopback_allows_localhost() {
    let policy = SsrfPolicy::AllowLoopback;
    assert!(policy.validate_target_url("http://localhost:3000").is_ok());
}

#[test]
fn test_ssrf_allow_loopback_allows_127_0_0_1() {
    let policy = SsrfPolicy::AllowLoopback;
    assert!(policy.validate_target_url("http://127.0.0.1:8080").is_ok());
}

#[test]
fn test_ssrf_allow_loopback_still_rejects_file() {
    let policy = SsrfPolicy::AllowLoopback;
    assert!(policy.validate_target_url("file:///etc/hosts").is_err());
}

#[test]
fn test_ssrf_allow_loopback_still_rejects_metadata() {
    let policy = SsrfPolicy::AllowLoopback;
    assert!(policy
        .validate_target_url("http://169.254.169.254/")
        .is_err());
}

#[test]
fn test_ssrf_allow_loopback_still_rejects_rfc1918() {
    let policy = SsrfPolicy::AllowLoopback;
    assert!(policy.validate_target_url("http://10.1.2.3/").is_err());
}

#[test]
fn test_ssrf_allow_loopback_allows_public() {
    let policy = SsrfPolicy::AllowLoopback;
    assert!(policy.validate_target_url("https://google.com").is_ok());
}

#[test]
fn test_ssrf_custom_allowlist_allows_matching_prefix() {
    let policy = SsrfPolicy::CustomAllowlist(vec![
        "https://example.com".to_string(),
        "https://api.github.com".to_string(),
    ]);
    assert!(policy.validate_target_url("https://example.com/path").is_ok());
}

#[test]
fn test_ssrf_custom_allowlist_rejects_non_matching() {
    let policy = SsrfPolicy::CustomAllowlist(vec!["https://example.com".to_string()]);
    assert!(policy.validate_target_url("https://other.com").is_err());
}

#[test]
fn test_ssrf_custom_allowlist_rejects_file_scheme() {
    let policy = SsrfPolicy::CustomAllowlist(vec!["file://".to_string()]);
    // file:// is rejected before the allowlist check.
    assert!(policy.validate_target_url("file:///etc/passwd").is_err());
}

#[test]
fn test_ssrf_custom_allowlist_empty_allows_nothing() {
    let policy = SsrfPolicy::CustomAllowlist(vec![]);
    assert!(policy.validate_target_url("https://example.com").is_err());
}

// ---- CrawlSessionSpec tests (8+ tests) ----

#[test]
fn test_crawl_session_spec_serialization() {
    let spec = CrawlSessionSpec {
        name: "test-session".to_string(),
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
        ssrf_policy: SsrfPolicy::StrictPublicOnly,
    };
    let json = serde_json::to_string(&spec).expect("serialize");
    assert!(json.contains("test-session"));
    // Serde uses snake_case by default with rename_all.
    assert!(json.contains("strict_public_only") || json.contains("StrictPublicOnly"));
}

#[test]
fn test_crawl_session_spec_deserialization() {
    let json = r#"{
        "name": "session-1",
        "template": "browser-agent",
        "vcpus": 2,
        "mem_mib": 2048,
        "ssrf_policy": "allow_loopback"
    }"#;
    let spec: CrawlSessionSpec = serde_json::from_str(json).expect("deserialize");
    assert_eq!(spec.name, "session-1");
    assert_eq!(spec.ssrf_policy, SsrfPolicy::AllowLoopback);
}

#[test]
fn test_crawl_session_spec_allows_arbitrary_name() {
    let spec = CrawlSessionSpec {
        name: "my-crawl-session-42".to_string(),
        template: "coding-agent".to_string(),
        vcpus: 1,
        mem_mib: 1024,
        ssrf_policy: SsrfPolicy::StrictPublicOnly,
    };
    assert_eq!(spec.name, "my-crawl-session-42");
}

#[test]
fn test_crawl_session_spec_vcpus_mem_fields() {
    let spec = CrawlSessionSpec {
        name: "session".to_string(),
        template: "test".to_string(),
        vcpus: 8,
        mem_mib: 16384,
        ssrf_policy: SsrfPolicy::AllowLoopback,
    };
    assert_eq!(spec.vcpus, 8);
    assert_eq!(spec.mem_mib, 16384);
}

#[test]
fn test_crawl_session_spec_clone() {
    let original = CrawlSessionSpec {
        name: "test".to_string(),
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        ssrf_policy: SsrfPolicy::StrictPublicOnly,
    };
    let cloned = original.clone();
    assert_eq!(original.name, cloned.name);
    assert_eq!(original.vcpus, cloned.vcpus);
}

// ---- CrawlArtifact tests (6+ tests) ----

#[test]
fn test_crawl_artifact_construction() {
    let artifact = CrawlArtifact {
        path: "/workspace/output.html".to_string(),
        bytes: b"<html>...</html>".to_vec(),
        mime_type: "text/html".to_string(),
    };
    assert_eq!(artifact.path, "/workspace/output.html");
    assert_eq!(artifact.bytes.len(), 16);
    assert_eq!(artifact.mime_type, "text/html");
}

#[test]
fn test_crawl_artifact_empty_bytes() {
    let artifact = CrawlArtifact {
        path: "/workspace/empty.txt".to_string(),
        bytes: vec![],
        mime_type: "text/plain".to_string(),
    };
    assert!(artifact.bytes.is_empty());
}

#[test]
fn test_crawl_artifact_clone() {
    let original = CrawlArtifact {
        path: "/workspace/screenshot.png".to_string(),
        bytes: vec![137, 80, 78, 71],
        mime_type: "image/png".to_string(),
    };
    let cloned = original.clone();
    assert_eq!(original.path, cloned.path);
    assert_eq!(original.bytes, cloned.bytes);
}

#[test]
fn test_crawl_artifact_various_mime_types() {
    let mime_types = vec![
        "text/html",
        "application/json",
        "image/png",
        "image/jpeg",
        "text/csv",
    ];
    for mime in mime_types {
        let artifact = CrawlArtifact {
            path: "/workspace/file".to_string(),
            bytes: vec![0],
            mime_type: mime.to_string(),
        };
        assert_eq!(artifact.mime_type, mime);
    }
}

// ---- CrawlOutcome tests (8+ tests) ----

#[test]
fn test_crawl_outcome_success() {
    let outcome = CrawlOutcome {
        session_name: "test-session".to_string(),
        sandbox_id: "sbx-123".to_string(),
        exit_code: 0,
        stdout: "Crawl complete\n".to_string(),
        stderr: String::new(),
        success: true,
    };
    assert!(outcome.is_success());
}

#[test]
fn test_crawl_outcome_failure() {
    let outcome = CrawlOutcome {
        session_name: "test-session".to_string(),
        sandbox_id: "sbx-123".to_string(),
        exit_code: 1,
        stdout: String::new(),
        stderr: "Error: connection refused".to_string(),
        success: false,
    };
    assert!(!outcome.is_success());
}

#[test]
fn test_crawl_outcome_serialization() {
    let outcome = CrawlOutcome {
        session_name: "session-1".to_string(),
        sandbox_id: "sbx-abc".to_string(),
        exit_code: 0,
        stdout: "Done".to_string(),
        stderr: String::new(),
        success: true,
    };
    let json = serde_json::to_string(&outcome).expect("serialize");
    assert!(json.contains("session-1"));
    assert!(json.contains("sbx-abc"));
}

#[test]
fn test_crawl_outcome_deserialization() {
    let json = r#"{
        "session_name": "sess-42",
        "sandbox_id": "sbx-def",
        "exit_code": 0,
        "stdout": "Complete",
        "stderr": "",
        "success": true
    }"#;
    let outcome: CrawlOutcome = serde_json::from_str(json).expect("deserialize");
    assert_eq!(outcome.session_name, "sess-42");
    assert!(outcome.success);
}

#[test]
fn test_crawl_outcome_clone() {
    let original = CrawlOutcome {
        session_name: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 0,
        stdout: "OK".to_string(),
        stderr: String::new(),
        success: true,
    };
    let cloned = original.clone();
    assert_eq!(original.session_name, cloned.session_name);
    assert_eq!(original.exit_code, cloned.exit_code);
}

// ---- Client framing tests (12+ tests) ----

#[test]
fn test_exit_sentinel_prefix() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__OBSCURA_CVM_EXIT__:");
}

#[test]
fn test_cmd_done_prefix() {
    assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
}

#[test]
fn test_extract_exit_code_with_sentinel() {
    let raw = "__OBSCURA_CVM_EXIT__:42\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 42);
    assert!(!clean.contains("__OBSCURA"));
}

#[test]
fn test_extract_exit_code_with_cmd_done() {
    let raw = "__CMD_DONE__:7\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 7);
    assert!(!clean.contains("__CMD_DONE"));
}

#[test]
fn test_extract_exit_code_sentinel_precedence() {
    // Adapter sentinel takes precedence over daemon marker.
    let raw = "__OBSCURA_CVM_EXIT__:99\n__CMD_DONE__:1\n";
    let (_, code) = extract_exit_code(raw);
    assert_eq!(code, 99);
}

#[test]
fn test_extract_exit_code_no_sentinel() {
    let raw = "some output\n";
    let (_, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
}

#[test]
fn test_build_wrapped_command() {
    let wrapped = build_wrapped_command("echo hello");
    assert!(wrapped.contains("echo hello"));
    assert!(wrapped.contains("__OBSCURA_CVM_EXIT__"));
    assert!(wrapped.contains("$__rc"));
}

#[test]
fn test_shell_quote() {
    let quoted = shell_quote("hello world");
    assert!(quoted.starts_with('\''));
    assert!(quoted.ends_with('\''));
}

#[test]
fn test_shell_quote_with_embedded_quote() {
    let quoted = shell_quote("it's a test");
    assert!(quoted.contains(r"'\''"));
}

#[test]
fn test_build_command_with_timeout() {
    let cmd = build_command_with_timeout("ls -la", Some("/workspace"), Some(30));
    assert!(cmd.contains("cd"));
    assert!(cmd.contains("/workspace"));
    assert!(cmd.contains("timeout"));
    assert!(cmd.contains("30"));
}

#[test]
fn test_build_command_without_timeout() {
    let cmd = build_command_with_timeout("echo test", None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn test_build_command_with_cwd_no_timeout() {
    let cmd = build_command_with_timeout("pwd", Some("/tmp"), None);
    assert!(cmd.contains("cd"));
    assert!(!cmd.contains("timeout"));
}

// ---- Base64 tests (6+ tests) ----

#[test]
fn test_encode_base64() {
    let encoded = encode_base64(b"hello");
    assert_eq!(encoded, "aGVsbG8=");
}

#[test]
fn test_decode_base64_lenient() {
    let decoded = decode_base64_lenient("aGVsbG8=").expect("decode");
    assert_eq!(decoded, b"hello");
}

#[test]
fn test_decode_base64_lenient_with_whitespace() {
    // Linux base64 wraps at 76 columns; test with embedded newlines.
    let decoded = decode_base64_lenient("aGVsbG8=\n").expect("decode");
    assert_eq!(decoded, b"hello");
}

#[test]
fn test_decode_base64_lenient_empty() {
    let decoded = decode_base64_lenient("").expect("decode");
    assert!(decoded.is_empty());
}

#[test]
fn test_base64_round_trip() {
    let original = b"The quick brown fox jumps over the lazy dog";
    let encoded = encode_base64(original);
    let decoded = decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, original);
}

#[test]
fn test_decode_base64_lenient_invalid() {
    let result = decode_base64_lenient("not-valid-base64!!!");
    assert!(result.is_none());
}

// ---- DaemonExec parsing tests (5+ tests) ----

#[test]
fn test_daemon_exec_clean_stdout_parsing() {
    let json = r#"{
        "daemon": {
            "clean_stdout": "output here",
            "exit_code": 0
        }
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    assert_eq!(resp.raw_stdout(), "output here");
}

#[test]
fn test_daemon_exec_stdout_fallback() {
    let json = r#"{
        "daemon": {
            "stdout": "fallback output",
            "exit_code": 1
        }
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    assert_eq!(resp.raw_stdout(), "fallback output");
}

#[test]
fn test_daemon_exec_stderr_parsing() {
    let json = r#"{
        "daemon": {
            "stderr": "error message"
        }
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    assert_eq!(resp.raw_stderr(), "error message");
}

#[test]
fn test_daemon_exec_exit_code_fallback() {
    let json = r#"{
        "daemon": {
            "exit_code": 42
        }
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    assert_eq!(resp.daemon_exit_code(), 42);
}

#[test]
fn test_into_outcome_normalizes_sentinel() {
    let json = r#"{
        "daemon": {
            "clean_stdout": "__OBSCURA_CVM_EXIT__:5\n"
        }
    }"#;
    let resp: ExecResponse = serde_json::from_str(json).expect("parse");
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 5);
}

// ---- Config tests (6+ tests) ----

#[test]
fn test_chrono_vm_config_defaults() {
    let cfg = ChronoVmConfig::new("https://api.test.com", "key123");
    assert_eq!(cfg.base_url, "https://api.test.com");
    assert_eq!(cfg.api_key, "key123");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
}

#[test]
fn test_chrono_vm_config_trailing_slash_normalized() {
    let cfg = ChronoVmConfig::new("https://example.com///", "k");
    assert_eq!(cfg.base_url, "https://example.com");
}

#[test]
fn test_chrono_vm_config_builder_template() {
    let cfg = ChronoVmConfig::new("https://base.com", "k").with_template("custom-template");
    assert_eq!(cfg.template, "custom-template");
}

#[test]
fn test_chrono_vm_config_builder_vcpus() {
    let cfg = ChronoVmConfig::new("https://base.com", "k").with_vcpus(8);
    assert_eq!(cfg.vcpus, 8);
}

#[test]
fn test_chrono_vm_config_builder_mem_mib() {
    let cfg = ChronoVmConfig::new("https://base.com", "k").with_mem_mib(8192);
    assert_eq!(cfg.mem_mib, 8192);
}

#[test]
fn test_chrono_vm_config_builder_workspace_dir() {
    let cfg = ChronoVmConfig::new("https://base.com", "k").with_workspace_dir("/custom");
    assert_eq!(cfg.workspace_dir, "/custom");
}

// ---- Error mapping tests (6+ tests) ----

#[test]
fn test_error_kind_invalid() {
    let err = Error::Invalid("bad input".to_string());
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn test_error_kind_denied() {
    let err = Error::Denied("forbidden".to_string());
    assert_eq!(err.kind(), ErrorKind::Denied);
}

#[test]
fn test_error_kind_unavailable() {
    let err = Error::Unavailable("service down".to_string());
    assert_eq!(err.kind(), ErrorKind::Unavailable);
}

#[test]
fn test_error_kind_timeout() {
    let err = Error::Timeout("took too long".to_string());
    assert_eq!(err.kind(), ErrorKind::Timeout);
}

#[test]
fn test_error_display() {
    let err = Error::Invalid("test message".to_string());
    let display = format!("{err}");
    assert!(display.contains("test message"));
}

#[test]
fn test_error_kind_display() {
    let kind = ErrorKind::Denied;
    assert_eq!(format!("{kind}"), "denied");
}

// ---- Misc helper tests (4+ tests) ----

#[test]
fn test_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
    assert!(!is_timeout_exit(42));
}

#[test]
fn test_extract_checkpoint_id() {
    let json = serde_json::json!({
        "daemon": {
            "ckpt_id": "ckpt-123"
        }
    });
    let ckpt = extract_checkpoint_id(&json);
    assert_eq!(ckpt, Some("ckpt-123".to_string()));
}

#[test]
fn test_extract_checkpoint_id_fallback() {
    let json = serde_json::json!({
        "ckpt_id": "ckpt-456"
    });
    let ckpt = extract_checkpoint_id(&json);
    assert_eq!(ckpt, Some("ckpt-456".to_string()));
}

#[test]
fn test_map_status_error_404() {
    let err = map_status_error(
        reqwest::StatusCode::NOT_FOUND,
        "not found",
        "test",
    );
    assert!(matches!(err, Error::Unavailable(_)));
}