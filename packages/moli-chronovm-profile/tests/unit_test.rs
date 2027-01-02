//! Comprehensive unit tests for the Moli ChronoVM profile crate.

use moli_chronovm_profile::*;

// ---- RenderMode tests ----

#[test]
fn test_render_mode_structure_first_serialization() {
    let mode = RenderMode::StructureFirst;
    let json = serde_json::to_string(&mode).expect("serialize");
    assert!(json.contains("structure_first"));
}

#[test]
fn test_render_mode_pixels_on_demand_serialization() {
    let mode = RenderMode::PixelsOnDemand;
    let json = serde_json::to_string(&mode).expect("serialize");
    assert!(json.contains("pixels_on_demand"));
}

#[test]
fn test_render_mode_full_desktop_serialization() {
    let mode = RenderMode::FullDesktop;
    let json = serde_json::to_string(&mode).expect("serialize");
    assert!(json.contains("full_desktop"));
}

#[test]
fn test_render_mode_structure_first_deserialization() {
    let json = r#""structure_first""#;
    let mode: RenderMode = serde_json::from_str(json).expect("deserialize");
    assert_eq!(mode, RenderMode::StructureFirst);
}

#[test]
fn test_render_mode_pixels_on_demand_deserialization() {
    let json = r#""pixels_on_demand""#;
    let mode: RenderMode = serde_json::from_str(json).expect("deserialize");
    assert_eq!(mode, RenderMode::PixelsOnDemand);
}

#[test]
fn test_render_mode_full_desktop_deserialization() {
    let json = r#""full_desktop""#;
    let mode: RenderMode = serde_json::from_str(json).expect("deserialize");
    assert_eq!(mode, RenderMode::FullDesktop);
}

#[test]
fn test_render_mode_equality() {
    assert_eq!(RenderMode::StructureFirst, RenderMode::StructureFirst);
    assert_eq!(RenderMode::PixelsOnDemand, RenderMode::PixelsOnDemand);
    assert_eq!(RenderMode::FullDesktop, RenderMode::FullDesktop);
    assert_ne!(RenderMode::StructureFirst, RenderMode::PixelsOnDemand);
    assert_ne!(RenderMode::PixelsOnDemand, RenderMode::FullDesktop);
}

#[test]
fn test_render_mode_clone() {
    let mode = RenderMode::StructureFirst;
    #[allow(clippy::clone_on_copy)]
    let cloned = mode.clone();
    assert_eq!(mode, cloned);
}

#[test]
fn test_render_mode_hash() {
    use std::collections::HashSet;
    let mut set = HashSet::new();
    set.insert(RenderMode::StructureFirst);
    set.insert(RenderMode::StructureFirst);
    assert_eq!(set.len(), 1);
}

// ---- ProfileSpec validation tests ----

#[test]
fn test_profile_spec_valid_validates() {
    let spec = ProfileSpec {
        profile_name: "test-profile".to_string(),
        template: "coding-agent".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 2,
        mem_mib: 2048,
        cdp_port: 9222,
    };
    assert!(spec.validate().is_ok());
}

#[test]
fn test_profile_spec_empty_name_rejected() {
    let spec = ProfileSpec {
        profile_name: "".to_string(),
        template: "coding-agent".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 2,
        mem_mib: 2048,
        cdp_port: 9222,
    };
    let result = spec.validate();
    assert!(result.is_err());
    if let Err(Error::Invalid(msg)) = result {
        assert!(msg.contains("profile_name"));
    } else {
        panic!("expected Invalid error");
    }
}

#[test]
fn test_profile_spec_whitespace_name_rejected() {
    let spec = ProfileSpec {
        profile_name: "   ".to_string(),
        template: "coding-agent".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 2,
        mem_mib: 2048,
        cdp_port: 9222,
    };
    assert!(spec.validate().is_err());
}

#[test]
fn test_profile_spec_zero_vcpus_rejected() {
    let spec = ProfileSpec {
        profile_name: "test".to_string(),
        template: "coding-agent".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 0,
        mem_mib: 2048,
        cdp_port: 9222,
    };
    let result = spec.validate();
    assert!(result.is_err());
    if let Err(Error::Invalid(msg)) = result {
        assert!(msg.contains("vcpus"));
    } else {
        panic!("expected Invalid error");
    }
}

#[test]
fn test_profile_spec_zero_mem_rejected() {
    let spec = ProfileSpec {
        profile_name: "test".to_string(),
        template: "coding-agent".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 2,
        mem_mib: 0,
        cdp_port: 9222,
    };
    let result = spec.validate();
    assert!(result.is_err());
    if let Err(Error::Invalid(msg)) = result {
        assert!(msg.contains("mem_mib"));
    } else {
        panic!("expected Invalid error");
    }
}

#[test]
fn test_profile_spec_zero_cdp_port_rejected() {
    let spec = ProfileSpec {
        profile_name: "test".to_string(),
        template: "coding-agent".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 2,
        mem_mib: 2048,
        cdp_port: 0,
    };
    let result = spec.validate();
    assert!(result.is_err());
    if let Err(Error::Invalid(msg)) = result {
        assert!(msg.contains("cdp_port"));
    } else {
        panic!("expected Invalid error");
    }
}

#[test]
fn test_profile_spec_serialization() {
    let spec = ProfileSpec {
        profile_name: "test-profile".to_string(),
        template: "coding-agent".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 4,
        mem_mib: 4096,
        cdp_port: 9223,
    };
    let json = serde_json::to_string(&spec).expect("serialize");
    assert!(json.contains("test-profile"));
    assert!(json.contains("structure_first"));
    assert!(json.contains("9223"));
}

#[test]
fn test_profile_spec_deserialization() {
    let json = r#"{
        "profile_name": "profile-1",
        "template": "browser-agent",
        "render_mode": "pixels_on_demand",
        "vcpus": 2,
        "mem_mib": 2048,
        "cdp_port": 9224
    }"#;
    let spec: ProfileSpec = serde_json::from_str(json).expect("deserialize");
    assert_eq!(spec.profile_name, "profile-1");
    assert_eq!(spec.render_mode, RenderMode::PixelsOnDemand);
    assert_eq!(spec.cdp_port, 9224);
}

#[test]
fn test_profile_spec_all_render_modes() {
    let spec1 = ProfileSpec {
        profile_name: "p1".to_string(),
        template: "t".to_string(),
        render_mode: RenderMode::StructureFirst,
        vcpus: 2,
        mem_mib: 2048,
        cdp_port: 9222,
    };
    let spec2 = ProfileSpec {
        profile_name: "p2".to_string(),
        template: "t".to_string(),
        render_mode: RenderMode::PixelsOnDemand,
        vcpus: 2,
        mem_mib: 2048,
        cdp_port: 9222,
    };
    let spec3 = ProfileSpec {
        profile_name: "p3".to_string(),
        template: "t".to_string(),
        render_mode: RenderMode::FullDesktop,
        vcpus: 2,
        mem_mib: 2048,
        cdp_port: 9222,
    };
    assert!(spec1.validate().is_ok());
    assert!(spec2.validate().is_ok());
    assert!(spec3.validate().is_ok());
}

// ---- CookieJarEntry tests ----

#[test]
fn test_cookie_jar_entry_serialization() {
    let entry = CookieJarEntry {
        domain: "example.com".to_string(),
        name: "session".to_string(),
        value: "abc123".to_string(),
        secure: true,
        http_only: false,
    };
    let json = serde_json::to_string(&entry).expect("serialize");
    assert!(json.contains("example.com"));
    assert!(json.contains("session"));
    assert!(json.contains("abc123"));
    assert!(json.contains("\"secure\":true"));
    assert!(json.contains("\"http_only\":false"));
}

#[test]
fn test_cookie_jar_entry_deserialization() {
    let json = r#"{
        "domain": "test.com",
        "name": "auth",
        "value": "token456",
        "secure": true,
        "http_only": true
    }"#;
    let entry: CookieJarEntry = serde_json::from_str(json).expect("deserialize");
    assert_eq!(entry.domain, "test.com");
    assert_eq!(entry.name, "auth");
    assert_eq!(entry.value, "token456");
    assert!(entry.secure);
    assert!(entry.http_only);
}

#[test]
fn test_cookie_jar_entry_equality() {
    let entry1 = CookieJarEntry {
        domain: "example.com".to_string(),
        name: "cookie".to_string(),
        value: "val".to_string(),
        secure: false,
        http_only: false,
    };
    let entry2 = CookieJarEntry {
        domain: "example.com".to_string(),
        name: "cookie".to_string(),
        value: "val".to_string(),
        secure: false,
        http_only: false,
    };
    assert_eq!(entry1, entry2);
}

#[test]
fn test_cookie_jar_entry_clone() {
    let entry = CookieJarEntry {
        domain: "example.com".to_string(),
        name: "test".to_string(),
        value: "val".to_string(),
        secure: true,
        http_only: false,
    };
    let cloned = entry.clone();
    assert_eq!(entry, cloned);
}

#[test]
fn test_cookie_jar_entry_hash() {
    use std::collections::HashSet;
    let entry = CookieJarEntry {
        domain: "example.com".to_string(),
        name: "test".to_string(),
        value: "val".to_string(),
        secure: false,
        http_only: false,
    };
    let mut set = HashSet::new();
    set.insert(entry.clone());
    set.insert(entry.clone());
    assert_eq!(set.len(), 1);
}

#[test]
fn test_cookie_jar_vec_serialization() {
    let cookies = vec![
        CookieJarEntry {
            domain: "example.com".to_string(),
            name: "c1".to_string(),
            value: "v1".to_string(),
            secure: true,
            http_only: false,
        },
        CookieJarEntry {
            domain: "test.com".to_string(),
            name: "c2".to_string(),
            value: "v2".to_string(),
            secure: false,
            http_only: true,
        },
    ];
    let json = serde_json::to_string(&cookies).expect("serialize");
    assert!(json.contains("example.com"));
    assert!(json.contains("test.com"));
}

// ---- ProfileCheckpoint tests ----

#[test]
fn test_profile_checkpoint_construction() {
    let checkpoint = ProfileCheckpoint {
        profile_name: "test-profile".to_string(),
        sandbox_id: "sb-123".to_string(),
        ckpt_id: "ckpt-456".to_string(),
        render_mode: RenderMode::StructureFirst,
    };
    assert_eq!(checkpoint.profile_name, "test-profile");
    assert_eq!(checkpoint.sandbox_id, "sb-123");
    assert_eq!(checkpoint.ckpt_id, "ckpt-456");
    assert_eq!(checkpoint.render_mode, RenderMode::StructureFirst);
}

#[test]
fn test_profile_checkpoint_clone() {
    let checkpoint = ProfileCheckpoint {
        profile_name: "p".to_string(),
        sandbox_id: "s".to_string(),
        ckpt_id: "c".to_string(),
        render_mode: RenderMode::PixelsOnDemand,
    };
    let cloned = checkpoint.clone();
    assert_eq!(cloned.profile_name, "p");
    assert_eq!(cloned.render_mode, RenderMode::PixelsOnDemand);
}

// ---- CdpOutcome tests ----

#[test]
fn test_cdp_outcome_success() {
    let outcome = CdpOutcome {
        profile_name: "test".to_string(),
        sandbox_id: "sb".to_string(),
        exit_code: 0,
        stdout: "output".to_string(),
        stderr: String::new(),
        success: true,
    };
    assert!(outcome.is_success());
}

#[test]
fn test_cdp_outcome_failure() {
    let outcome = CdpOutcome {
        profile_name: "test".to_string(),
        sandbox_id: "sb".to_string(),
        exit_code: 1,
        stdout: String::new(),
        stderr: "error".to_string(),
        success: false,
    };
    assert!(!outcome.is_success());
}

#[test]
fn test_cdp_outcome_serialization() {
    let outcome = CdpOutcome {
        profile_name: "profile-1".to_string(),
        sandbox_id: "sandbox-1".to_string(),
        exit_code: 0,
        stdout: "success".to_string(),
        stderr: String::new(),
        success: true,
    };
    let json = serde_json::to_string(&outcome).expect("serialize");
    assert!(json.contains("profile-1"));
    assert!(json.contains("sandbox-1"));
    assert!(json.contains("\"exit_code\":0"));
}

// ---- Client helper function tests ----

#[test]
fn test_shell_quote_simple() {
    let quoted = shell_quote("hello");
    assert_eq!(quoted, "'hello'");
}

#[test]
fn test_shell_quote_with_single_quote() {
    let quoted = shell_quote("it's");
    assert_eq!(quoted, "'it'\\''s'");
}

#[test]
fn test_shell_quote_with_spaces() {
    let quoted = shell_quote("hello world");
    assert_eq!(quoted, "'hello world'");
}

#[test]
fn test_build_command_with_timeout_no_cwd_no_timeout() {
    let cmd = build_command_with_timeout("echo test", None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn test_build_command_with_timeout_cwd_no_timeout() {
    let cmd = build_command_with_timeout("echo test", Some("/workspace"), None);
    assert!(cmd.contains("cd '/workspace' && echo test"));
}

#[test]
fn test_build_command_with_timeout_no_cwd_with_timeout() {
    let cmd = build_command_with_timeout("echo test", None, Some(30));
    assert!(cmd.contains("timeout 30"));
    assert!(cmd.contains("echo test"));
}

#[test]
fn test_build_wrapped_command() {
    let wrapped = build_wrapped_command("echo test");
    assert!(wrapped.contains("echo test"));
    assert!(wrapped.contains("__MOLI_CVM_EXIT__"));
    assert!(wrapped.contains("__rc=$?"));
}

#[test]
fn test_extract_exit_code_clean() {
    let raw = "hello\n__MOLI_CVM_EXIT__:0\nworld\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert!(!clean.contains("__MOLI_CVM_EXIT__"));
    assert!(clean.contains("hello"));
    assert!(clean.contains("world"));
}

#[test]
fn test_extract_exit_code_sentinel() {
    let raw = "__MOLI_CVM_EXIT__:42\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 42);
    assert!(clean.is_empty() || clean == "\n");
}

#[test]
fn test_extract_exit_code_cmd_done() {
    let raw = "__CMD_DONE__:7\n";
    let (_, code) = extract_exit_code(raw);
    assert_eq!(code, 7);
}

#[test]
fn test_extract_exit_code_multiple_sentinels() {
    let raw = "output\n__MOLI_CVM_EXIT__:1\n__CMD_DONE__:2\n";
    let (_, code) = extract_exit_code(raw);
    assert_eq!(code, 1);
}

#[test]
fn test_encode_decode_base64() {
    let data = b"hello world";
    let encoded = encode_base64(data);
    let decoded = decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, data);
}

#[test]
fn test_decode_base64_lenient_empty() {
    let decoded = decode_base64_lenient("").expect("decode");
    assert_eq!(decoded, Vec::<u8>::new());
}

#[test]
fn test_decode_base64_lenient_with_whitespace() {
    let encoded = "aGVs\n bG8=";
    let decoded = decode_base64_lenient(encoded).expect("decode");
    assert!(!decoded.is_empty());
}

#[test]
fn test_decode_base64_invalid() {
    let result = decode_base64_lenient("not-valid-base64!!!");
    assert!(result.is_none());
}

#[test]
fn test_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
    assert!(!is_timeout_exit(42));
}

#[test]
fn test_map_status_error_401() {
    let status = reqwest::StatusCode::UNAUTHORIZED;
    let err = map_status_error(status, "unauthorized", "test_op");
    match err {
        Error::Denied(msg) => assert!(msg.contains("401")),
        _ => panic!("expected Denied"),
    }
}

#[test]
fn test_map_status_error_404() {
    let status = reqwest::StatusCode::NOT_FOUND;
    let err = map_status_error(status, "not found", "test_op");
    match err {
        Error::Unavailable(msg) => assert!(msg.contains("404")),
        _ => panic!("expected Unavailable"),
    }
}

#[test]
fn test_map_status_error_500() {
    let status = reqwest::StatusCode::INTERNAL_SERVER_ERROR;
    let err = map_status_error(status, "server error", "test_op");
    match err {
        Error::Http { operation, message } => {
            assert_eq!(operation, "test_op");
            assert!(message.contains("500"));
        }
        _ => panic!("expected Http"),
    }
}

#[test]
fn test_extract_checkpoint_id_from_daemon() {
    let resp = serde_json::json!({
        "daemon": {
            "ckpt_id": "ckpt-123"
        }
    });
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, Some("ckpt-123".to_string()));
}

#[test]
fn test_extract_checkpoint_id_fallback() {
    let resp = serde_json::json!({
        "checkpoint_id": "ckpt-456"
    });
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, Some("ckpt-456".to_string()));
}

#[test]
fn test_extract_checkpoint_id_missing() {
    let resp = serde_json::json!({});
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, None);
}

// ---- Config tests ----

#[test]
fn test_chrono_vm_config_new() {
    let cfg = ChronoVmConfig::new("https://api.example.com/", "key123");
    assert_eq!(cfg.base_url, "https://api.example.com");
    assert_eq!(cfg.api_key, "key123");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
}

#[test]
fn test_chrono_vm_config_with_template() {
    let cfg = ChronoVmConfig::new("https://example.com", "key")
        .with_template("browser-template");
    assert_eq!(cfg.template, "browser-template");
}

#[test]
fn test_chrono_vm_config_with_vcpus() {
    let cfg = ChronoVmConfig::new("https://example.com", "key")
        .with_vcpus(8);
    assert_eq!(cfg.vcpus, 8);
}

#[test]
fn test_chrono_vm_config_with_mem_mib() {
    let cfg = ChronoVmConfig::new("https://example.com", "key")
        .with_mem_mib(8192);
    assert_eq!(cfg.mem_mib, 8192);
}

#[test]
fn test_chrono_vm_config_with_workspace_dir() {
    let cfg = ChronoVmConfig::new("https://example.com", "key")
        .with_workspace_dir("/custom/workspace");
    assert_eq!(cfg.workspace_dir, "/custom/workspace");
}

// ---- Error mapping tests ----

#[test]
fn test_error_kind_classification() {
    assert_eq!(Error::Invalid("test".to_string()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Unsupported("test".to_string()).kind(), ErrorKind::Unsupported);
    assert_eq!(Error::Denied("test".to_string()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Timeout("test".to_string()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("test".to_string()).kind(), ErrorKind::Io);
    assert_eq!(
        Error::Http {
            operation: "test",
            message: "msg".to_string()
        }
        .kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Decode {
            operation: "test",
            message: "msg".to_string()
        }
        .kind(),
        ErrorKind::Failed
    );
}

#[test]
fn test_error_display() {
    let err = Error::Invalid("test error".to_string());
    let display = format!("{err}");
    assert!(display.contains("invalid"));
    assert!(display.contains("test error"));
}

#[test]
fn test_error_kind_display() {
    assert_eq!(format!("{}", ErrorKind::Invalid), "invalid");
    assert_eq!(format!("{}", ErrorKind::Failed), "failed");
    assert_eq!(format!("{}", ErrorKind::Timeout), "timeout");
}

#[test]
fn test_from_reqwest_error() {
    let _: Error = Error::Http {
        operation: "test",
        message: "msg".to_string(),
    };
}

#[test]
fn test_from_serde_json_error() {
    let json_err = serde_json::from_str::<String>("invalid").unwrap_err();
    let err: Error = json_err.into();
    match err {
        Error::Decode { operation, .. } => assert_eq!(operation, "json"),
        _ => panic!("expected Decode"),
    }
}

#[test]
fn test_missing_api_key_error() {
    let err = Error::MissingApiKey;
    let display = format!("{err}");
    assert!(display.contains("API key"));
}

// ---- ExecOutcome tests ----

#[test]
fn test_exec_outcome_success() {
    let outcome = ExecOutcome {
        stdout: "output".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(outcome.is_success());
}

#[test]
fn test_exec_outcome_failure() {
    let outcome = ExecOutcome {
        stdout: String::new(),
        stderr: "error".to_string(),
        exit_code: 1,
    };
    assert!(!outcome.is_success());
}

// ---- Build script helpers ----

#[test]
fn test_build_mkdir_script() {
    let script = build_mkdir_script("/workspace");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("/workspace"));
}

#[test]
fn test_build_read_file_script() {
    let script = build_read_file_script("/workspace/file.txt");
    assert!(script.contains("base64"));
    assert!(script.contains("/workspace/file.txt"));
}

#[test]
fn test_build_write_file_script() {
    let script = build_write_file_script("/workspace/file.txt", "aGVsbG8=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
    assert!(script.contains("/workspace/file.txt"));
}