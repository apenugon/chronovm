//! Comprehensive integration tests for the exo ChronoVM backend.
//!
//! Covers: serde contracts, wire field names, sandbox/checkpoint id precedence,
//! timeout+cd wrapping, sentinel parsing, base64 round-trip, validation without
//! HTTP, error mapping, lifecycle mocks.

#[cfg(test)]
mod tests {
    use exo_chronovm_backend::{
        client::{
            build_command_with_timeout, build_mkdir_script, build_read_file_script,
            build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
            extract_checkpoint_id, extract_exit_code, shell_quote, ChronoVmConfig,
            CreateSandboxRequest, CreateSandboxResponse, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
            DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR,
        },
        contract::{
            AgentDefinition, AgentHandle, ExecOutcome, SessionId,
            ThreadInfo, ThreadOptions, ThreadStatus, CHRONOVM_BACKEND_NAME,
        },
        error::BackendError,
    };

    // ---- 1. Serde contracts and wire field names ----

    #[test]
    fn test_create_sandbox_request_serializes_correct_fields() {
        let req = CreateSandboxRequest {
            template: "coding-agent".to_string(),
            vcpus: 4,
            mem_mib: 4096,
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["template"], "coding-agent");
        assert_eq!(json["vcpus"], 4);
        assert_eq!(json["mem_mib"], 4096);
    }

    #[test]
    fn test_agent_definition_serde_round_trip() {
        let def = AgentDefinition {
            name: "test-agent".to_string(),
            template: Some("custom-template".to_string()),
            vcpus: Some(8),
            mem_mib: Some(8192),
            env: [
                ("API_KEY".to_string(), "secret".to_string()),
                ("MODEL".to_string(), "gpt-4".to_string()),
            ]
            .iter()
            .cloned()
            .collect(),
            workspace_dir: Some("/home/agent/workspace".to_string()),
            artifacts: [("/workspace/artifact.txt".to_string(), "content".to_string())]
                .iter()
                .cloned()
                .collect(),
        };
        let json = serde_json::to_string(&def).unwrap();
        let decoded: AgentDefinition = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.name, "test-agent");
        assert_eq!(decoded.template, Some("custom-template".to_string()));
        assert_eq!(decoded.vcpus, Some(8));
        assert_eq!(decoded.mem_mib, Some(8192));
    }

    #[test]
    fn test_agent_definition_defaults() {
        let def = AgentDefinition::default();
        assert_eq!(def.name, "");
        assert!(def.template.is_none());
        assert!(def.vcpus.is_none());
        assert!(def.mem_mib.is_none());
        assert!(def.env.is_empty());
        assert!(def.workspace_dir.is_none());
        assert!(def.artifacts.is_empty());
    }

    #[test]
    fn test_thread_options_serde() {
        let opts = ThreadOptions {
            harness: Some("claude-code".to_string()),
            model: Some("opus-4".to_string()),
            cwd: Some("/workspace/thread".to_string()),
            timeout_secs: Some(300),
        };
        let json = serde_json::to_string(&opts).unwrap();
        let decoded: ThreadOptions = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.harness, Some("claude-code".to_string()));
        assert_eq!(decoded.model, Some("opus-4".to_string()));
        assert_eq!(decoded.timeout_secs, Some(300));
    }

    #[test]
    fn test_exec_outcome_serde() {
        let outcome = ExecOutcome {
            stdout: "hello".to_string(),
            stderr: "warn".to_string(),
            exit_code: 42,
        };
        let json = serde_json::to_string(&outcome).unwrap();
        let decoded: ExecOutcome = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.stdout, "hello");
        assert_eq!(decoded.stderr, "warn");
        assert_eq!(decoded.exit_code, 42);
    }

    // ---- 2. Sandbox ID precedence (vm_id -> sandbox_id -> id -> daemon.*) ----

    #[test]
    fn test_create_sandbox_response_prefers_vm_id() {
        let json = serde_json::json!({
            "vm_id": "sbx-top-1",
            "sandbox_id": "sbx-second",
            "id": "sbx-third",
            "daemon": {"vm_id": "sbx-daemon-last"}
        });
        let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.resolved_sandbox_id(), Some("sbx-top-1".to_string()));
    }

    #[test]
    fn test_create_sandbox_response_falls_back_to_sandbox_id() {
        let json = serde_json::json!({
            "sandbox_id": "sbx-second",
            "id": "sbx-third"
        });
        let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.resolved_sandbox_id(), Some("sbx-second".to_string()));
    }

    #[test]
    fn test_create_sandbox_response_falls_back_to_id() {
        let json = serde_json::json!({
            "id": "sbx-third"
        });
        let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.resolved_sandbox_id(), Some("sbx-third".to_string()));
    }

    #[test]
    fn test_create_sandbox_response_uses_daemon_vm_id_as_last_resort() {
        let json = serde_json::json!({
            "daemon": {"vm_id": "sbx-daemon"}
        });
        let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.resolved_sandbox_id(), Some("sbx-daemon".to_string()));
    }

    #[test]
    fn test_create_sandbox_response_empty_id_returns_none() {
        let json = serde_json::json!({
            "vm_id": ""
        });
        let resp: CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.resolved_sandbox_id(), None);
    }

    #[test]
    fn test_extract_checkpoint_id_prefers_daemon() {
        let json = serde_json::json!({
            "daemon": {"ckpt_id": "ckpt-daemon"},
            "ckpt_id": "ckpt-top",
            "checkpoint_id": "ckpt-alt",
            "id": "ckpt-last"
        });
        assert_eq!(
            extract_checkpoint_id(&json),
            Some("ckpt-daemon".to_string())
        );
    }

    #[test]
    fn test_extract_checkpoint_id_falls_back_to_ckpt_id() {
        let json = serde_json::json!({
            "ckpt_id": "ckpt-top",
            "checkpoint_id": "ckpt-alt",
            "id": "ckpt-last"
        });
        assert_eq!(extract_checkpoint_id(&json), Some("ckpt-top".to_string()));
    }

    #[test]
    fn test_extract_checkpoint_id_falls_back_to_checkpoint_id() {
        let json = serde_json::json!({
            "checkpoint_id": "ckpt-alt",
            "id": "ckpt-last"
        });
        assert_eq!(
            extract_checkpoint_id(&json),
            Some("ckpt-alt".to_string())
        );
    }

    #[test]
    fn test_extract_checkpoint_id_falls_back_to_id() {
        let json = serde_json::json!({
            "id": "ckpt-last"
        });
        assert_eq!(extract_checkpoint_id(&json), Some("ckpt-last".to_string()));
    }

    #[test]
    fn test_extract_checkpoint_id_missing_returns_none() {
        let json = serde_json::json!({
            "unrelated": "value"
        });
        assert_eq!(extract_checkpoint_id(&json), None);
    }

    // ---- 3. Timeout + cd wrapping ----

    #[test]
    fn test_build_command_with_timeout_no_cwd_no_timeout() {
        let cmd = build_command_with_timeout("echo hello", None, None);
        assert_eq!(cmd, "echo hello");
    }

    #[test]
    fn test_build_command_with_timeout_cwd_no_timeout() {
        let cmd = build_command_with_timeout("echo hello", Some("/workspace"), None);
        assert_eq!(cmd, "cd '/workspace' && echo hello");
    }

    #[test]
    fn test_build_command_with_timeout_cwd_with_timeout() {
        let cmd = build_command_with_timeout("echo hello", Some("/workspace"), Some(30));
        assert_eq!(cmd, "timeout 30 sh -c 'cd '\\''/workspace'\\'' && echo hello'");
    }

    #[test]
    fn test_build_command_with_timeout_no_cwd_with_timeout() {
        let cmd = build_command_with_timeout("echo hello", None, Some(60));
        assert_eq!(cmd, "timeout 60 sh -c 'echo hello'");
    }

    #[test]
    fn test_build_command_with_timeout_zero_timeout_ignored() {
        let cmd = build_command_with_timeout("echo test", Some("/dir"), Some(0));
        assert_eq!(cmd, "cd '/dir' && echo test");
    }

    // ---- 4. Sentinel parsing ----

    #[test]
    fn test_build_wrapped_command_format() {
        let wrapped = build_wrapped_command("echo hello");
        assert!(wrapped.contains("(echo hello)"));
        assert!(wrapped.contains("__EXO_CVM_EXIT__:"));
        assert!(wrapped.contains("%s"));
        assert!(wrapped.contains("$__rc"));
    }

    #[test]
    fn test_extract_exit_code_from_sentinel() {
        let stdout = "output\n__EXO_CVM_EXIT__:42\n";
        let (clean, code) = extract_exit_code(stdout);
        assert_eq!(code, 42);
        assert_eq!(clean, "output\n");
    }

    #[test]
    fn test_extract_exit_code_no_sentinel() {
        let stdout = "plain output\n";
        let (clean, code) = extract_exit_code(stdout);
        assert_eq!(code, 0); // UNKNOWN_EXIT_CODE
        assert_eq!(clean, "plain output\n");
    }

    #[test]
    fn test_extract_exit_code_empty_stdout() {
        let stdout = "";
        let (clean, code) = extract_exit_code(stdout);
        assert_eq!(code, 0);
        assert_eq!(clean, "");
    }

    #[test]
    fn test_extract_exit_code_sentinel_only() {
        let stdout = "__EXO_CVM_EXIT__:127\n";
        let (clean, code) = extract_exit_code(stdout);
        assert_eq!(code, 127);
        assert_eq!(clean, "");
    }

    // ---- 5. Base64 round-trip ----

    #[test]
    fn test_encode_base64_simple() {
        let bytes = b"hello";
        let encoded = encode_base64(bytes);
        assert_eq!(encoded, "aGVsbG8=");
    }

    #[test]
    fn test_decode_base64_lenient_simple() {
        let payload = "aGVsbG8=";
        let decoded = decode_base64_lenient(payload);
        assert_eq!(decoded, Some(b"hello".to_vec()));
    }

    #[test]
    fn test_decode_base64_lenient_with_whitespace() {
        let payload = "aGVs\nbG8=  ";
        let decoded = decode_base64_lenient(payload);
        assert_eq!(decoded, Some(b"hello".to_vec()));
    }

    #[test]
    fn test_base64_round_trip() {
        let original = b"some binary data \x00\x01\xff";
        let encoded = encode_base64(original);
        let decoded = decode_base64_lenient(&encoded);
        assert_eq!(decoded, Some(original.to_vec()));
    }

    #[test]
    fn test_decode_base64_lenient_empty_string() {
        let decoded = decode_base64_lenient("");
        assert_eq!(decoded, Some(Vec::new()));
    }

    #[test]
    fn test_decode_base64_lenient_invalid() {
        let payload = "not-valid-base64!!";
        let decoded = decode_base64_lenient(payload);
        assert!(decoded.is_none() || decoded == Some(Vec::new()));
    }

    // ---- 6. Validation without HTTP ----

    #[test]
    fn test_agent_definition_validate_empty_name() {
        let def = AgentDefinition::default();
        let result = def.validate("");
        assert!(result.is_err());
    }

    #[test]
    fn test_agent_definition_validate_valid() {
        let def = AgentDefinition::new("valid-agent");
        let result = def.validate("valid-agent");
        assert!(result.is_ok());
    }

    #[test]
    fn test_agent_definition_validate_blank_template() {
        let def = AgentDefinition::new("agent").with_template("");
        let result = def.validate("agent");
        assert!(result.is_err());
    }

    #[test]
    fn test_agent_definition_validate_zero_vcpus() {
        let def = AgentDefinition::new("agent").with_vcpus(0);
        let result = def.validate("agent");
        assert!(result.is_err());
    }

    #[test]
    fn test_agent_definition_validate_zero_mem_mib() {
        let def = AgentDefinition::new("agent").with_mem_mib(0);
        let result = def.validate("agent");
        assert!(result.is_err());
    }

    #[test]
    fn test_agent_definition_validate_relative_workspace_dir() {
        let def = AgentDefinition::new("agent").with_workspace_dir("relative/path");
        let result = def.validate("agent");
        assert!(result.is_err());
    }

    #[test]
    fn test_agent_definition_validate_absolute_workspace_dir() {
        let def = AgentDefinition::new("agent").with_workspace_dir("/abs/path");
        let result = def.validate("agent");
        assert!(result.is_ok());
    }

    #[test]
    fn test_agent_definition_validate_relative_artifact_path() {
        let def = AgentDefinition::new("agent").with_artifact("relative/artifact", "content");
        let result = def.validate("agent");
        assert!(result.is_err());
    }

    #[test]
    fn test_agent_definition_validate_absolute_artifact_path() {
        let def = AgentDefinition::new("agent").with_artifact("/abs/artifact", "content");
        let result = def.validate("agent");
        assert!(result.is_ok());
    }

    // ---- 7. Shell quoting ----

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
    fn test_shell_quote_empty() {
        let quoted = shell_quote("");
        assert_eq!(quoted, "''");
    }

    // ---- 8. File I/O scripts ----

    #[test]
    fn test_build_write_file_script_format() {
        let script = build_write_file_script("/workspace/file.txt", "aGVsbG8=");
        assert!(script.contains("mkdir -p"));
        assert!(script.contains("dirname"));
        assert!(script.contains("base64 -d"));
        assert!(script.contains("/workspace/file.txt"));
    }

    #[test]
    fn test_build_read_file_script_format() {
        let script = build_read_file_script("/workspace/file.txt");
        assert!(script.starts_with("base64"));
        assert!(script.contains("/workspace/file.txt"));
    }

    #[test]
    fn test_build_mkdir_script_format() {
        let script = build_mkdir_script("/workspace");
        assert_eq!(script, "mkdir -p '/workspace'");
    }

    // ---- 9. Error mapping and error kinds ----

    #[test]
    fn test_backend_error_invalid_kind() {
        let err = BackendError::Invalid("test".to_string());
        assert_eq!(err.kind(), exo_chronovm_backend::BackendErrorKind::Invalid);
    }

    #[test]
    fn test_backend_error_missing_api_key_kind() {
        let err = BackendError::MissingApiKey;
        assert_eq!(err.kind(), exo_chronovm_backend::BackendErrorKind::Invalid);
    }

    #[test]
    fn test_backend_error_denied_kind() {
        let err = BackendError::Denied("forbidden".to_string());
        assert_eq!(err.kind(), exo_chronovm_backend::BackendErrorKind::Denied);
    }

    #[test]
    fn test_backend_error_terminated_kind() {
        let err = BackendError::Terminated("VM gone".to_string());
        assert_eq!(
            err.kind(),
            exo_chronovm_backend::BackendErrorKind::Terminated
        );
    }

    // ---- 10. AgentDefinition helpers ----

    #[test]
    fn test_agent_definition_effective_workspace_dir_default() {
        let def = AgentDefinition::default();
        assert_eq!(def.effective_workspace_dir(), DEFAULT_WORKSPACE_DIR);
    }

    #[test]
    fn test_agent_definition_effective_workspace_dir_custom() {
        let def = AgentDefinition::new("agent").with_workspace_dir("/custom/dir");
        assert_eq!(def.effective_workspace_dir(), "/custom/dir");
    }

    #[test]
    fn test_agent_definition_effective_workspace_dir_home_expansion() {
        let def = AgentDefinition::new("agent").with_workspace_dir("~/workspace");
        assert_eq!(def.effective_workspace_dir(), "/root/workspace");
    }

    #[test]
    fn test_agent_definition_effective_template_default() {
        let def = AgentDefinition::default();
        assert_eq!(def.effective_template("fallback"), "fallback");
    }

    #[test]
    fn test_agent_definition_effective_template_custom() {
        let def = AgentDefinition::new("agent").with_template("custom");
        assert_eq!(def.effective_template("fallback"), "custom");
    }

    #[test]
    fn test_agent_definition_effective_vcpus_default() {
        let def = AgentDefinition::default();
        assert_eq!(def.effective_vcpus(4), 4);
    }

    #[test]
    fn test_agent_definition_effective_vcpus_custom() {
        let def = AgentDefinition::new("agent").with_vcpus(8);
        assert_eq!(def.effective_vcpus(4), 8);
    }

    #[test]
    fn test_agent_definition_effective_mem_mib_default() {
        let def = AgentDefinition::default();
        assert_eq!(def.effective_mem_mib(2048), 2048);
    }

    // ---- 11. ThreadOptions helpers ----

    #[test]
    fn test_thread_options_effective_cwd_with_cwd() {
        let opts = ThreadOptions::from_harness("test").with_cwd("/custom");
        assert_eq!(opts.effective_cwd("/default"), "/custom");
    }

    #[test]
    fn test_thread_options_effective_cwd_without_cwd() {
        let opts = ThreadOptions::from_harness("test");
        assert_eq!(opts.effective_cwd("/default"), "/default");
    }

    #[test]
    fn test_thread_options_effective_cwd_home_expansion() {
        let opts = ThreadOptions::from_harness("test").with_cwd("~/thread");
        assert_eq!(opts.effective_cwd("/default"), "/root/thread");
    }

    // ---- 12. AgentHandle helpers ----

    #[test]
    fn test_agent_handle_is_valid() {
        let handle = AgentHandle::new("agent", "agent-slug", "sbx-123");
        assert!(handle.is_valid());
    }

    #[test]
    fn test_agent_handle_is_invalid_empty_id() {
        let handle = AgentHandle {
            id: "".to_string(),
            name: "agent".to_string(),
            slug: "slug".to_string(),
            sandbox_id: "sbx-123".to_string(),
        };
        assert!(!handle.is_valid());
    }

    #[test]
    fn test_agent_handle_derive_slug_simple() {
        let slug = AgentHandle::derive_slug("My Agent!");
        assert_eq!(slug, "my-agent");
    }

    #[test]
    fn test_agent_handle_derive_slug_empty_becomes_agent() {
        let slug = AgentHandle::derive_slug("");
        assert_eq!(slug, "agent");
    }

    #[test]
    fn test_agent_handle_derive_slug_truncation() {
        let long = "a".repeat(100);
        let slug = AgentHandle::derive_slug(&long);
        assert!(slug.len() <= 63);
    }

    // ---- 13. SessionId ----

    #[test]
    fn test_session_id_round_trip() {
        let sid = SessionId::new("test-session");
        assert_eq!(sid.as_str(), "test-session");
    }

    #[test]
    fn test_session_id_is_empty() {
        let sid = SessionId::new("");
        assert!(sid.is_empty());
    }

    #[test]
    fn test_session_id_serde() {
        let sid = SessionId::new("my-session");
        let json = serde_json::to_string(&sid).unwrap();
        let decoded: SessionId = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.as_str(), "my-session");
    }

    // ---- 14. ThreadInfo builders ----

    #[test]
    fn test_thread_info_ready_builder() {
        let info = ThreadInfo::ready("t1", "sbx-1", "/workspace");
        assert_eq!(info.thread_id, "t1");
        assert_eq!(info.sandbox_id, "sbx-1");
        assert_eq!(info.cwd, "/workspace");
        assert_eq!(info.status, ThreadStatus::Ready);
    }

    #[test]
    fn test_thread_info_created_builder() {
        let info = ThreadInfo::created("t2", "sbx-2", "/dir");
        assert_eq!(info.status, ThreadStatus::Created);
    }

    // ---- 15. ExecOutcome helpers ----

    #[test]
    fn test_exec_outcome_is_success() {
        let outcome = ExecOutcome::ok("output");
        assert!(outcome.is_success());
    }

    #[test]
    fn test_exec_outcome_is_failure() {
        let outcome = ExecOutcome::failure(1, "error");
        assert!(!outcome.is_success());
    }

    // ---- 16. Backend constants ----

    #[test]
    fn test_backend_name_constant() {
        assert_eq!(CHRONOVM_BACKEND_NAME, "chronovm");
    }

    #[test]
    fn test_default_constants() {
        assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
        assert_eq!(DEFAULT_VCPUS, 2);
        assert_eq!(DEFAULT_MEM_MIB, 2048);
        assert_eq!(DEFAULT_WORKSPACE_DIR, "/workspace");
    }

    // ---- 17. Config helpers ----

    #[test]
    fn test_chronovm_config_new_trailing_slashes() {
        let cfg = ChronoVmConfig::new("https://chronovm.com///", "key");
        assert_eq!(cfg.base_url, "https://chronovm.com");
    }

    #[test]
    fn test_chronovm_config_new_defaults() {
        let cfg = ChronoVmConfig::new("https://chronovm.com", "key");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    }

    #[test]
    fn test_chronovm_config_builders() {
        let cfg = ChronoVmConfig::new("https://chronovm.com", "key")
            .with_template("custom")
            .with_vcpus(4)
            .with_mem_mib(4096)
            .with_workspace_dir("/custom");
        assert_eq!(cfg.template, "custom");
        assert_eq!(cfg.vcpus, 4);
        assert_eq!(cfg.mem_mib, 4096);
        assert_eq!(cfg.workspace_dir, "/custom");
    }

    // ---- 18. Environment variable lookups ----

    #[test]
    fn test_config_from_lookup_unset() {
        let result = ChronoVmConfig::from_lookup("DEFINITELY_NOT_SET_VAR_12345");
        assert!(result.is_none());
    }

    #[test]
    fn test_config_from_lookup_empty() {
        let var_name = format!("TEST_CHRONOVM_EMPTY_{}", std::process::id());
        std::env::set_var(&var_name, "");
        let result = ChronoVmConfig::from_lookup(&var_name);
        assert!(result.is_none());
        std::env::remove_var(&var_name);
    }

    #[test]
    fn test_config_from_lookup_present() {
        // Use a unique var name to avoid races with other tests
        let var_name = format!("TEST_CHRONOVM_VAR_{}", std::process::id());
        std::env::set_var(&var_name, "  value  ");
        let result = ChronoVmConfig::from_lookup(&var_name);
        assert_eq!(result, Some("value".to_string()));
        std::env::remove_var(&var_name);
    }
}