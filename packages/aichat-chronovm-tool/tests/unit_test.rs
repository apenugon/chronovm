//! Unit tests for aichat-chronovm-tool.

use aichat_chronovm_tool::{
    client::{
        build_command_with_timeout, build_mkdir_script, build_read_file_script,
        build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
        extract_checkpoint_id, extract_exit_code, shell_quote, ChronoVmConfig, ExecOutcome,
        ExecResponse, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
        EXIT_SENTINEL_PREFIX,
    },
    declarations::{function_declarations, FunctionDeclaration},
    ChronoVmAiChatRunner, Error,
};

#[cfg(test)]
mod tests {
    use super::*;

    // ---- Config & env tests ----

    #[test]
    fn test_config_new_trims_trailing_slashes() {
        let cfg = ChronoVmConfig::new("https://example.com/", "key");
        assert_eq!(cfg.base_url, "https://example.com");
        assert_eq!(cfg.api_key, "key");
    }

    #[test]
    fn test_config_defaults() {
        let cfg = ChronoVmConfig::new(DEFAULT_BASE_URL, "key");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    }

    #[test]
    fn test_config_from_lookup_unset() {
        assert!(ChronoVmConfig::from_lookup("NONEXISTENT_VAR_XYZ").is_none());
    }

    #[test]
    fn test_config_from_lookup_empty() {
        std::env::set_var("EMPTY_TEST_VAR", "");
        assert!(ChronoVmConfig::from_lookup("EMPTY_TEST_VAR").is_none());
        std::env::remove_var("EMPTY_TEST_VAR");
    }

    // ---- Shell quoting tests ----

    #[test]
    fn test_shell_quote_simple() {
        assert_eq!(shell_quote("hello"), "'hello'");
    }

    #[test]
    fn test_shell_quote_with_single_quotes() {
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn test_shell_quote_empty() {
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn test_shell_quote_special_chars() {
        let quoted = shell_quote("$HOME && ls");
        assert!(quoted.contains("$HOME"));
        assert!(quoted.contains("&&"));
    }

    // ---- Command building tests ----

    #[test]
    fn test_build_command_no_timeout() {
        let cmd = build_command_with_timeout("echo test", None, None);
        assert_eq!(cmd, "echo test");
    }

    #[test]
    fn test_build_command_with_cwd() {
        let cmd = build_command_with_timeout("echo test", Some("/tmp"), None);
        assert_eq!(cmd, "cd '/tmp' && echo test");
    }

    #[test]
    fn test_build_command_with_timeout() {
        let cmd = build_command_with_timeout("echo test", None, Some(30));
        assert_eq!(cmd, "timeout 30 sh -c 'echo test'");
    }

    #[test]
    fn test_build_command_with_cwd_and_timeout() {
        let cmd = build_command_with_timeout("ls", Some("/workspace"), Some(60));
        assert!(cmd.contains("timeout 60"));
        assert!(cmd.contains("sh -c"));
        // The inner command contains cd with the quoted path
        assert!(cmd.contains("/workspace"));
    }

    #[test]
    fn test_build_command_timeout_zero_ignored() {
        let cmd = build_command_with_timeout("echo test", None, Some(0));
        assert_eq!(cmd, "echo test");
    }

    #[test]
    fn test_build_wrapped_command_sentinel() {
        let wrapped = build_wrapped_command("echo hello");
        assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
        assert!(wrapped.contains("$__rc"));
        assert!(wrapped.contains("printf"));
    }

    #[test]
    fn test_build_wrapped_command_percent_s_format() {
        // CRITICAL: printf format must use %s, not $__rc inside single quotes
        let wrapped = build_wrapped_command("true");
        assert!(wrapped.contains("printf '\\n"));
        assert!(wrapped.contains("%s\\n' \"$__rc\""));
    }

    // ---- File I/O script tests ----

    #[test]
    fn test_build_write_file_script() {
        let script = build_write_file_script("/workspace/file.txt", "SGVsbG8=");
        assert!(script.contains("mkdir -p"));
        assert!(script.contains("dirname"));
        assert!(script.contains("base64 -d"));
        assert!(script.contains("/workspace/file.txt"));
    }

    #[test]
    fn test_build_read_file_script() {
        let script = build_read_file_script("/workspace/file.txt");
        assert!(script.contains("base64"));
        assert!(script.contains("/workspace/file.txt"));
    }

    #[test]
    fn test_build_mkdir_script() {
        let script = build_mkdir_script("/workspace");
        assert_eq!(script, "mkdir -p '/workspace'");
    }

    // ---- Base64 tests ----

    #[test]
    fn test_encode_base64_simple() {
        let encoded = encode_base64(b"hello");
        assert_eq!(encoded, "aGVsbG8=");
    }

    #[test]
    fn test_decode_base64_lenient_no_whitespace() {
        let decoded = decode_base64_lenient("aGVsbG8=");
        assert_eq!(decoded, Some(b"hello".to_vec()));
    }

    #[test]
    fn test_decode_base64_lenient_with_newlines() {
        let decoded = decode_base64_lenient("aGVsbG8=\n");
        assert_eq!(decoded, Some(b"hello".to_vec()));
    }

    #[test]
    fn test_decode_base64_lenient_with_spaces() {
        let decoded = decode_base64_lenient("aGVs bG8=");
        assert_eq!(decoded, Some(b"hello".to_vec()));
    }

    #[test]
    fn test_decode_base64_lenient_empty() {
        let decoded = decode_base64_lenient("");
        assert_eq!(decoded, Some(vec![]));
    }

    #[test]
    fn test_base64_round_trip() {
        let original = b"The quick brown fox jumps over the lazy dog!";
        let encoded = encode_base64(original);
        let decoded = decode_base64_lenient(&encoded);
        assert_eq!(decoded, Some(original.to_vec()));
    }

    // ---- Exit code extraction tests ----

    #[test]
    fn test_extract_exit_code_success() {
        let raw = "output line\n__AICHAT_CVM_EXIT__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(code, 0);
        assert!(clean.contains("output line"));
        assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
    }

    #[test]
    fn test_extract_exit_code_failure() {
        let raw = "error\n__AICHAT_CVM_EXIT__:1\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(code, 1);
        assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
    }

    #[test]
    fn test_extract_exit_code_no_sentinel() {
        let raw = "just output\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(code, 0); // defaults to 0
        assert_eq!(clean, "just output\n");
    }

    // ---- ExecResponse parsing tests ----

    #[test]
    fn test_exec_response_daemon_clean_stdout() {
        let json = r#"{
            "daemon": {
                "clean_stdout": "output from daemon",
                "exit_code": 0
            }
        }"#;
        let resp: ExecResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.raw_stdout(), "output from daemon");
        assert_eq!(resp.daemon_exit_code(), 0);
    }

    #[test]
    fn test_exec_response_toplevel_stdout() {
        let json = r#"{
            "stdout": "output from top level",
            "exit_code": 0
        }"#;
        let resp: ExecResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.raw_stdout(), "output from top level");
    }

    #[test]
    fn test_exec_response_prefers_daemon() {
        let json = r#"{
            "stdout": "toplevel output",
            "daemon": {
                "clean_stdout": "daemon output"
            }
        }"#;
        let resp: ExecResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.raw_stdout(), "daemon output");
    }

    #[test]
    fn test_exec_into_outcome_with_sentinel() {
        let json = r#"{
            "daemon": {
                "clean_stdout": "real output\n__AICHAT_CVM_EXIT__:0\n",
                "exit_code": 0
            }
        }"#;
        let resp: ExecResponse = serde_json::from_str(json).unwrap();
        let outcome = resp.into_outcome();
        assert_eq!(outcome.exit_code, 0);
        assert!(outcome.stdout.contains("real output"));
        assert!(!outcome.stdout.contains(EXIT_SENTINEL_PREFIX));
    }

    #[test]
    fn test_exec_outcome_is_success() {
        let outcome = ExecOutcome {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: 0,
        };
        assert!(outcome.is_success());

        let outcome2 = ExecOutcome {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: 1,
        };
        assert!(!outcome2.is_success());
    }

    // ---- Checkpoint ID extraction tests ----

    #[test]
    fn test_extract_checkpoint_id_daemon() {
        let json = serde_json::json!({
            "daemon": {
                "ckpt_id": "ckpt-123"
            }
        });
        let id = extract_checkpoint_id(&json);
        assert_eq!(id, Some("ckpt-123".to_string()));
    }

    #[test]
    fn test_extract_checkpoint_id_toplevel() {
        let json = serde_json::json!({
            "ckpt_id": "ckpt-456"
        });
        let id = extract_checkpoint_id(&json);
        assert_eq!(id, Some("ckpt-456".to_string()));
    }

    #[test]
    fn test_extract_checkpoint_id_missing() {
        let json = serde_json::json!({});
        let id = extract_checkpoint_id(&json);
        assert_eq!(id, None);
    }

    // ---- Declarations tests ----

    #[test]
    fn test_function_declarations_count() {
        let decls = function_declarations();
        assert_eq!(decls.len(), 9);
    }

    #[test]
    fn test_function_declarations_all_unique() {
        let decls = function_declarations();
        let mut names: Vec<&str> = decls.iter().map(|d| d.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 9);
    }

    #[test]
    fn test_function_declarations_all_valid_json() {
        for decl in function_declarations() {
            // Verify parameters is valid JSON
            let json_str = serde_json::to_string(&decl.parameters).unwrap();
            assert!(serde_json::from_str::<serde_json::Value>(&json_str).is_ok());
        }
    }

    #[test]
    fn test_function_declaration_serialization() {
        let decl = FunctionDeclaration {
            name: "test_tool".to_string(),
            description: "A test tool".to_string(),
            parameters: serde_json::json!({"type": "object"}),
        };
        let json = serde_json::to_string(&decl).unwrap();
        assert!(json.contains("test_tool"));
        assert!(json.contains("A test tool"));
    }

    // ---- Runner setup tests ----

    #[test]
    fn test_runner_declarations_accessible() {
        let decls = ChronoVmAiChatRunner::declarations();
        assert_eq!(decls.len(), 9);
    }

    #[test]
    fn test_runner_tool_names() {
        let names = ChronoVmAiChatRunner::tool_names();
        assert_eq!(names.len(), 9);
        assert!(names.contains(&"chronovm_create_sandbox"));
        assert!(names.contains(&"chronovm_destroy"));
    }

    #[test]
    fn test_runner_tool_names_match_declarations() {
        let names: std::collections::HashSet<&str> =
            ChronoVmAiChatRunner::tool_names().into_iter().collect();
        let decls: std::collections::HashSet<String> = ChronoVmAiChatRunner::declarations()
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(names.len(), decls.len());
        for decl_name in decls {
            assert!(names.contains(decl_name.as_str()));
        }
    }

    // ---- Error tests ----

    #[test]
    fn test_error_kind_classification() {
        assert_eq!(Error::Invalid("test".to_string()).kind(), aichat_chronovm_tool::ErrorKind::Invalid);
        assert_eq!(Error::MissingApiKey.kind(), aichat_chronovm_tool::ErrorKind::Invalid);
        assert_eq!(Error::Denied("test".to_string()).kind(), aichat_chronovm_tool::ErrorKind::Denied);
        assert_eq!(Error::Timeout("test".to_string()).kind(), aichat_chronovm_tool::ErrorKind::Timeout);
    }

    #[test]
    fn test_error_display() {
        let err = Error::Invalid("test message".to_string());
        assert!(err.to_string().contains("invalid"));
        assert!(err.to_string().contains("test message"));
    }

    #[test]
    fn test_error_into_string() {
        let err = Error::MissingApiKey;
        let s = err.into_string();
        assert!(s.contains("CHRONOVM_API_KEY"));
    }

    // ---- Wire rules tests ----

    #[test]
    fn test_command_framing_has_sentinel_footer() {
        let wrapped = build_wrapped_command("echo test");
        // CRITICAL: printf uses %s with separate "$__rc" argv
        let lines: Vec<&str> = wrapped.lines().collect();
        assert!(lines.len() >= 2);
        let last_line = lines.last().unwrap();
        assert!(last_line.contains("printf"));
        assert!(last_line.contains(EXIT_SENTINEL_PREFIX));
    }

    #[test]
    fn test_command_timeout_wraps_in_sh_c() {
        let cmd = build_command_with_timeout("ls", None, Some(30));
        // CRITICAL: timeout must wrap as timeout <secs> sh -c '<inner>'
        assert!(cmd.starts_with("timeout 30 sh -c '"));
        assert!(cmd.ends_with("'"));
    }

    #[test]
    fn test_timeout_never_tries_to_exec_cd() {
        let cmd = build_command_with_timeout("echo test", Some("/workspace"), Some(30));
        // The inner command should contain cd with the quoted path
        // which is passed as sh -c argument, never cd as a direct timeout target
        assert!(cmd.contains("/workspace"));
        assert!(cmd.contains("cd"));
        assert!(cmd.contains("sh -c"));
    }
}