//! Unit tests for the Spider Agent ChronoVM sandbox adapter.

use spider_agent_chronovm_sandbox::client::*;
use spider_agent_chronovm_sandbox::*;
use serde_json::json;
use std::sync::Arc;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_tool_names() {
        let names = all_tool_names();
        assert_eq!(names.len(), 9);
        assert!(names.contains(&"chronovm_create_sandbox"));
        assert!(names.contains(&"chronovm_exec"));
        assert!(names.contains(&"chronovm_write_file"));
        assert!(names.contains(&"chronovm_read_file"));
        assert!(names.contains(&"chronovm_checkpoint"));
        assert!(names.contains(&"chronovm_fork"));
        assert!(names.contains(&"chronovm_sleep"));
        assert!(names.contains(&"chronovm_wake"));
        assert!(names.contains(&"chronovm_destroy"));
    }

    #[test]
    fn test_config_defaults() {
        let cfg = ChronoVmConfig::new("https://chronovm.com", "test-key");
        assert_eq!(cfg.base_url, "https://chronovm.com");
        assert_eq!(cfg.api_key, "test-key");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
        assert_eq!(cfg.workspace_dir, DEFAULT_WORKSPACE_DIR);
    }

    #[test]
    fn test_config_builder() {
        let cfg = ChronoVmConfig::new("https://example.com", "key")
            .with_template("desktop-agent")
            .with_vcpus(4)
            .with_mem_mib(4096)
            .with_workspace_dir("/custom");
        assert_eq!(cfg.base_url, "https://example.com");
        assert_eq!(cfg.template, "desktop-agent");
        assert_eq!(cfg.vcpus, 4);
        assert_eq!(cfg.mem_mib, 4096);
        assert_eq!(cfg.workspace_dir, "/custom");
    }

    #[test]
    fn test_config_trailing_slash() {
        let cfg = ChronoVmConfig::new("https://chronovm.com/", "key");
        assert_eq!(cfg.base_url, "https://chronovm.com");
    }

    #[test]
    fn test_error_kind_classification() {
        let err = Error::Invalid("bad input".to_string());
        assert_eq!(err.kind(), ErrorKind::Invalid);

        let err = Error::Auth("token expired".to_string());
        assert_eq!(err.kind(), ErrorKind::Auth);

        let err = Error::NotFound("sandbox missing".to_string());
        assert_eq!(err.kind(), ErrorKind::NotFound);

        let err = Error::RateLimit("too many requests".to_string());
        assert_eq!(err.kind(), ErrorKind::RateLimit);

        let err = Error::Unavailable("service down".to_string());
        assert_eq!(err.kind(), ErrorKind::Unavailable);

        let err = Error::Http {
            operation: "create",
            message: "500 error".to_string(),
        };
        assert_eq!(err.kind(), ErrorKind::Failed);

        let err = Error::Decode {
            operation: "exec",
            message: "malformed JSON".to_string(),
        };
        assert_eq!(err.kind(), ErrorKind::Failed);

        let err = Error::Process("command failed".to_string());
        assert_eq!(err.kind(), ErrorKind::Failed);

        let err = Error::Timeout("wall clock".to_string());
        assert_eq!(err.kind(), ErrorKind::Timeout);
    }

    #[test]
    fn test_error_display() {
        let err = Error::Invalid("test".to_string());
        assert_eq!(err.to_string(), "invalid: test");

        let err = Error::Auth("expired".to_string());
        assert_eq!(err.to_string(), "auth: expired");

        let err = Error::NotFound("missing".to_string());
        assert_eq!(err.to_string(), "not found: missing");

        let err = Error::RateLimit("throttled".to_string());
        assert_eq!(err.to_string(), "rate limit: throttled");
    }

    #[test]
    fn test_error_kind_display() {
        assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
        assert_eq!(ErrorKind::Auth.to_string(), "auth");
        assert_eq!(ErrorKind::NotFound.to_string(), "not_found");
        assert_eq!(ErrorKind::RateLimit.to_string(), "rate_limit");
        assert_eq!(ErrorKind::Unavailable.to_string(), "unavailable");
        assert_eq!(ErrorKind::Failed.to_string(), "failed");
        assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
        assert_eq!(ErrorKind::Io.to_string(), "io");
    }

    #[test]
    fn test_shell_quote_simple() {
        assert_eq!(shell_quote("hello"), "'hello'");
    }

    #[test]
    fn test_shell_quote_with_single_quotes() {
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn test_shell_quote_empty() {
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn test_build_command_with_timeout_no_cwd() {
        let cmd = build_command_with_timeout("ls", None, None);
        assert_eq!(cmd, "ls");
    }

    #[test]
    fn test_build_command_with_cwd() {
        let cmd = build_command_with_timeout("ls", Some("/workspace"), None);
        assert!(cmd.contains("cd '/workspace' && ls"));
    }

    #[test]
    fn test_build_command_with_timeout() {
        let cmd = build_command_with_timeout("sleep 10", None, Some(5));
        assert!(cmd.contains("timeout 5 sh -c"));
        assert!(cmd.contains("sleep 10"));
    }

    #[test]
    fn test_build_command_with_cwd_and_timeout() {
        let cmd = build_command_with_timeout("ls", Some("/workspace"), Some(30));
        assert!(cmd.contains("timeout 30 sh -c"));
        assert!(cmd.contains("cd "));
        assert!(cmd.contains("/workspace"));
        assert!(cmd.contains("&& ls"));
    }

    #[test]
    fn test_build_wrapped_command() {
        let wrapped = build_wrapped_command("echo test");
        assert!(wrapped.contains("__SPIDER_CVM_EXIT__:"));
        assert!(wrapped.contains("echo test"));
        assert!(wrapped.contains("__rc=$?"));
    }

    #[test]
    fn test_build_write_file_script() {
        let script = build_write_file_script("/workspace/test.txt", "SGVsbG8=");
        assert!(script.contains("mkdir -p"));
        assert!(script.contains("/workspace/test.txt"));
        assert!(script.contains("base64 -d"));
    }

    #[test]
    fn test_build_read_file_script() {
        let script = build_read_file_script("/workspace/test.txt");
        assert!(script.contains("base64"));
        assert!(script.contains("/workspace/test.txt"));
    }

    #[test]
    fn test_build_mkdir_script() {
        let script = build_mkdir_script("/workspace");
        assert_eq!(script, "mkdir -p '/workspace'");
    }

    #[test]
    fn test_extract_exit_code_no_sentinel() {
        let (clean, code) = extract_exit_code("output here\n");
        assert_eq!(code, 0);
        assert!(clean.contains("output here"));
    }

    #[test]
    fn test_extract_exit_code_with_sentinel() {
        let (clean, code) = extract_exit_code("output\n__SPIDER_CVM_EXIT__:42\n");
        assert_eq!(code, 42);
        assert!(!clean.contains("__SPIDER_CVM_EXIT__"));
    }

    #[test]
    fn test_extract_exit_code_with_cmd_done() {
        let (clean, code) = extract_exit_code("output\n__CMD_DONE__:0\n");
        assert_eq!(code, 0);
        assert!(!clean.contains("__CMD_DONE__"));
    }

    #[test]
    fn test_extract_exit_code_spider_takes_precedence() {
        let (_clean, code) = extract_exit_code(
            "__SPIDER_CVM_EXIT__:1\n__CMD_DONE__:0\n"
        );
        assert_eq!(code, 1);
    }

    #[test]
    fn test_encode_base64() {
        let bytes = b"Hello, World!";
        let encoded = encode_base64(bytes);
        assert_eq!(encoded, "SGVsbG8sIFdvcmxkIQ==");
    }

    #[test]
    fn test_decode_base64_lenient() {
        let decoded = decode_base64_lenient("SGVsbG8sIFdvcmxkIQ==");
        assert!(decoded.is_some());
        assert_eq!(decoded.unwrap(), b"Hello, World!");
    }

    #[test]
    fn test_decode_base64_with_whitespace() {
        let decoded = decode_base64_lenient("SGVsbG8s\nIFdvcmxk\nIQ==");
        assert!(decoded.is_some());
        assert_eq!(decoded.unwrap(), b"Hello, World!");
    }

    #[test]
    fn test_decode_base64_empty() {
        let decoded = decode_base64_lenient("");
        assert!(decoded.is_some());
        assert_eq!(decoded.unwrap(), b"");
    }

    #[test]
    fn test_decode_base64_invalid() {
        let decoded = decode_base64_lenient("not-valid-base64!");
        assert!(decoded.is_none());
    }

    #[test]
    fn test_extract_checkpoint_id_from_daemon() {
        let resp = json!({
            "daemon": {
                "ckpt_id": "ckpt-123"
            }
        });
        let id = extract_checkpoint_id(&resp);
        assert_eq!(id, Some("ckpt-123".to_string()));
    }

    #[test]
    fn test_extract_checkpoint_id_fallback() {
        let resp = json!({
            "ckpt_id": "ckpt-456"
        });
        let id = extract_checkpoint_id(&resp);
        assert_eq!(id, Some("ckpt-456".to_string()));
    }

    #[test]
    fn test_extract_checkpoint_id_missing() {
        let resp = json!({"status": "ok"});
        let id = extract_checkpoint_id(&resp);
        assert_eq!(id, None);
    }

    #[test]
    fn test_is_timeout_exit() {
        assert!(is_timeout_exit(124));
        assert!(is_timeout_exit(137));
        assert!(!is_timeout_exit(0));
        assert!(!is_timeout_exit(1));
    }

    #[test]
    fn test_map_status_error_400() {
        let err = map_status_error(
            reqwest::StatusCode::BAD_REQUEST,
            "bad request",
            "test",
        );
        assert_eq!(err.kind(), ErrorKind::Invalid);
    }

    #[test]
    fn test_map_status_error_401() {
        let err = map_status_error(
            reqwest::StatusCode::UNAUTHORIZED,
            "unauthorized",
            "test",
        );
        assert_eq!(err.kind(), ErrorKind::Auth);
    }

    #[test]
    fn test_map_status_error_404() {
        let err = map_status_error(
            reqwest::StatusCode::NOT_FOUND,
            "not found",
            "test",
        );
        assert_eq!(err.kind(), ErrorKind::NotFound);
    }

    #[test]
    fn test_map_status_error_429() {
        let err = map_status_error(
            reqwest::StatusCode::TOO_MANY_REQUESTS,
            "rate limited",
            "test",
        );
        assert_eq!(err.kind(), ErrorKind::Unavailable);
    }

    #[test]
    fn test_custom_tool_result_success() {
        let result = CustomToolResult::success(json!({"key": "value"}), 100);
        assert!(result.success);
        assert_eq!(result.status_code, 200);
        assert_eq!(result.body, json!({"key": "value"}));
        assert_eq!(result.elapsed_ms, 100);
    }

    #[test]
    fn test_custom_tool_result_failure() {
        let result = CustomToolResult::failure(500, json!({"error": "oops"}), 50);
        assert!(!result.success);
        assert_eq!(result.status_code, 500);
        assert_eq!(result.body, json!({"error": "oops"}));
        assert_eq!(result.elapsed_ms, 50);
    }

    #[tokio::test]
    async fn test_tool_definitions() {
        let engine = ChronoVmEngine::from_api_key("test-key").unwrap();
        let registry = SpiderChronoVmRegistry::new(Arc::new(engine)).await.unwrap();
        let defs = registry.tool_definitions().await;
        assert_eq!(defs.len(), 9);

        let create_def = defs.iter().find(|d| d.name == "chronovm_create_sandbox");
        assert!(create_def.is_some());
        let def = create_def.unwrap();
        assert!(def.description.contains("Provision"));
        assert_eq!(def.parameters["required"], json!(["name"]));
    }

    #[tokio::test]
    async fn test_dispatch_unknown_tool() {
        let engine = ChronoVmEngine::from_api_key("test-key").unwrap();
        let registry = SpiderChronoVmRegistry::new(Arc::new(engine)).await.unwrap();
        let result = registry.dispatch("unknown_tool", json!({})).await;
        assert!(result.is_err());
        match result {
            Err(Error::Invalid(msg)) => assert!(msg.contains("unknown_tool")),
            _ => panic!("expected Invalid error"),
        }
    }

    #[tokio::test]
    async fn test_engine_registry_concurrent() {
        let engine = ChronoVmEngine::from_api_key("test-key").unwrap();
        
        // Register multiple sandboxes concurrently
        let tasks: Vec<_> = (0..10)
            .map(|i| {
                let eng = ChronoVmEngine::from_api_key("test-key").unwrap();
                tokio::spawn(async move {
                    eng.register_sandbox(&format!("sandbox-{i}"), format!("sbx-{i}")).await;
                })
            })
            .collect();

        for task in tasks {
            task.await.unwrap();
        }

        let count = engine.tracked_sandbox_count().await;
        // Each spawned task created its own engine, so the main engine should have 0
        assert_eq!(count, 0);
    }

    #[test]
    fn test_exec_response_deserialize_daemon() {
        let json_str = r#"{
            "daemon": {
                "clean_stdout": "output here",
                "stderr": "",
                "exit_code": 0
            }
        }"#;
        let resp: client::ExecResponse = serde_json::from_str(json_str).unwrap();
        let outcome = resp.into_outcome();
        assert_eq!(outcome.exit_code, 0);
        assert_eq!(outcome.stdout, "output here\n");
    }

    #[test]
    fn test_exec_response_deserialize_top_level() {
        let json_str = r#"{
            "stdout": "output here",
            "stderr": "",
            "exit_code": 0
        }"#;
        let resp: client::ExecResponse = serde_json::from_str(json_str).unwrap();
        let outcome = resp.into_outcome();
        assert_eq!(outcome.exit_code, 0);
    }

    #[test]
    fn test_exec_response_with_sentinel() {
        let json_str = r#"{
            "stdout": "output\n__SPIDER_CVM_EXIT__:42\n",
            "stderr": "",
            "exit_code": 0
        }"#;
        let resp: client::ExecResponse = serde_json::from_str(json_str).unwrap();
        let outcome = resp.into_outcome();
        assert_eq!(outcome.exit_code, 42);
        assert_eq!(outcome.stdout, "output\n");
    }

    #[test]
    fn test_create_sandbox_response_extract_id() {
        use client::CreateSandboxResponse;

        let json_str = r#"{"vm_id": "sbx-123"}"#;
        let resp: CreateSandboxResponse = serde_json::from_str(json_str).unwrap();
        assert_eq!(resp.extract_sandbox_id(), Some("sbx-123".to_string()));
    }

    #[test]
    fn test_create_sandbox_response_fallback_sandbox_id() {
        use client::CreateSandboxResponse;

        let json_str = r#"{"sandbox_id": "sbx-456"}"#;
        let resp: CreateSandboxResponse = serde_json::from_str(json_str).unwrap();
        assert_eq!(resp.extract_sandbox_id(), Some("sbx-456".to_string()));
    }

    #[test]
    fn test_create_sandbox_response_fallback_id() {
        use client::CreateSandboxResponse;

        let json_str = r#"{"id": "sbx-789"}"#;
        let resp: CreateSandboxResponse = serde_json::from_str(json_str).unwrap();
        assert_eq!(resp.extract_sandbox_id(), Some("sbx-789".to_string()));
    }

    #[test]
    fn test_create_sandbox_response_daemon_last() {
        use client::CreateSandboxResponse;

        let json_str = r#"{
            "vm_id": "sbx-top",
            "daemon": {"vm_id": "sbx-daemon"}
        }"#;
        let resp: CreateSandboxResponse = serde_json::from_str(json_str).unwrap();
        assert_eq!(resp.extract_sandbox_id(), Some("sbx-top".to_string()));
    }

    #[tokio::test]
    async fn test_engine_create_and_register() {
        let engine = ChronoVmEngine::from_api_key("test-key").unwrap();
        let names = engine.tracked_sandbox_names().await;
        assert_eq!(names.len(), 0);

        engine.register_sandbox("test-vm", "sbx-123".to_string()).await;
        let names = engine.tracked_sandbox_names().await;
        assert_eq!(names.len(), 1);
        assert!(names.contains(&"test-vm".to_string()));
    }

    #[tokio::test]
    async fn test_engine_resolve_sandbox_id() {
        let engine = ChronoVmEngine::from_api_key("test-key").unwrap();
        engine.register_sandbox("my-vm", "sbx-real".to_string()).await;

        let resolved = engine.resolve_sandbox_id("my-vm").await;
        assert_eq!(resolved, "sbx-real");

        // Non-existent name returns the name itself
        let resolved = engine.resolve_sandbox_id("nonexistent").await;
        assert_eq!(resolved, "nonexistent");
    }

    #[tokio::test]
    async fn test_engine_unregister() {
        let engine = ChronoVmEngine::from_api_key("test-key").unwrap();
        engine.register_sandbox("vm-1", "sbx-1".to_string()).await;
        assert_eq!(engine.tracked_sandbox_count().await, 1);

        let removed = engine.unregister_take_sandbox("vm-1").await;
        assert_eq!(removed, Some("sbx-1".to_string()));
        assert_eq!(engine.tracked_sandbox_count().await, 0);
    }

    #[test]
    fn test_client_constants() {
        assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
        assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
        assert_eq!(DEFAULT_VCPUS, 2);
        assert_eq!(DEFAULT_MEM_MIB, 2048);
        assert_eq!(DEFAULT_WORKSPACE_DIR, "/workspace");
        assert_eq!(EXIT_SENTINEL_PREFIX, "__SPIDER_CVM_EXIT__:");
        assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
    }

    #[test]
    fn test_error_conversions() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file missing");
        let err: Error = io_err.into();
        assert!(matches!(err, Error::Io(_)));

        let json_err = serde_json::from_str::<serde_json::Value>("not json").unwrap_err();
        let err: Error = json_err.into();
        assert!(matches!(err, Error::Decode { .. }));
    }

    #[test]
    fn test_tool_spec_structure() {
        let spec = CustomToolSpec {
            name: "test_tool",
            description: "A test tool",
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "arg": {"type": "string"}
                }
            }),
            template_hint: "coding-agent",
        };
        assert_eq!(spec.name, "test_tool");
        assert_eq!(spec.description, "A test tool");
        assert_eq!(spec.template_hint, "coding-agent");
        assert_eq!(spec.parameters_schema["type"], json!("object"));
    }
}