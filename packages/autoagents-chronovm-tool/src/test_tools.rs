//! Unit tests using a lightweight local tokio::net::TcpListener HTTP mock server.

#[cfg(test)]
mod test_tools {
    #![allow(dead_code)]
    #![allow(clippy::module_inception)]

    use crate::{
        ToolRuntime, AA_EXIT_PREFIX, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX,
        ChronoVMCheckpointForkTool, ChronoVMConfig, ChronoVMSandboxClient, ChronoVMExecTool,
        ChronoVMRunCodeTool, DEFAULT_BASE_URL, DEFAULT_TEMPLATE, ToolCallError, ToolT,
    };
    use serde_json::{json, Value};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Build a shell-quoted string for safe interpolation (copy of lib.rs).
    fn shell_quote(s: &str) -> String {
        if s.is_empty() {
            return "''".to_string();
        }
        format!("'{}'", s.replace('\'', "'\\''" ))
    }

    /// Spin up a simple HTTP server on a local port and return the address.
    fn spawn_mock_server(_responses: Vec<(String, u16, String)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for (_path, status, body) in _responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                drop(stream);
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    #[tokio::test]
    async fn test_chronovm_config_from_explicit() {
        let cfg = ChronoVMConfig::new("http://test.local", "test-key");
        assert_eq!(cfg.base_url, "http://test.local");
        assert_eq!(cfg.api_key, "test-key");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, 4);
        assert_eq!(cfg.memory_mb, 2048);
    }

    #[tokio::test]
    async fn test_chronovm_config_with_options() {
        let cfg = ChronoVMConfig::new("http://test.local", "key")
            .with_template("custom-template")
            .with_vcpus(8)
            .with_memory_mb(4096);
        assert_eq!(cfg.template, "custom-template");
        assert_eq!(cfg.vcpus, 8);
        assert_eq!(cfg.memory_mb, 4096);
    }

    #[tokio::test]
    async fn test_chronovm_config_trim_base_url() {
        let cfg = ChronoVMConfig::new("http://test.local///", "key");
        assert_eq!(cfg.base_url, "http://test.local");
    }

    #[test]
    fn test_chronovm_config_from_env_missing_key() {
        let result = ChronoVMConfig::from_lookup(|_| None);
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_shell_quote() {
        assert_eq!(shell_quote("hello"), "'hello'");
        assert_eq!(shell_quote("hello world"), "'hello world'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn test_tool_error_runtime() {
        let err = ToolCallError::RuntimeError("test error".into());
        assert!(err.to_string().contains("test error"));
    }

    #[test]
    fn test_tool_error_serde() {
        let json_err = serde_json::from_str::<Value>("invalid").unwrap_err();
        let err = ToolCallError::SerdeError(json_err);
        assert!(err.to_string().contains("Serde Error"));
    }

    #[tokio::test]
    async fn test_exec_tool_metadata() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMExecTool::new(client);
        assert_eq!(tool.name(), "chronovm_exec");
        assert!(tool.description().contains("shell"));
        let schema = tool.args_schema();
        assert!(schema.get("properties").is_some());
        assert!(schema["properties"]["command"].is_object());
    }

    #[tokio::test]
    async fn test_run_code_tool_metadata() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMRunCodeTool::new(client);
        assert_eq!(tool.name(), "chronovm_run_code");
        assert!(tool.description().contains("Python"));
        let schema = tool.args_schema();
        assert!(schema["properties"]["language"].is_object());
        assert!(schema["properties"]["code"].is_object());
    }

    #[tokio::test]
    async fn test_checkpoint_fork_tool_metadata() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMCheckpointForkTool::new(client);
        assert_eq!(tool.name(), "chronovm_checkpoint_fork");
        assert!(tool.description().contains("checkpoint"));
        let schema = tool.args_schema();
        assert!(schema["properties"]["action"].is_object());
        let enum_vals = schema["properties"]["action"]["enum"].as_array().unwrap();
        assert!(enum_vals.iter().any(|v| v == "checkpoint"));
        assert!(enum_vals.iter().any(|v| v == "fork"));
    }

    #[tokio::test]
    async fn test_exec_tool_missing_command() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMExecTool::new(client);
        let result = tool.execute(json!({})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("missing"));
    }

    #[tokio::test]
    async fn test_run_code_tool_missing_language() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMRunCodeTool::new(client);
        let result = tool.execute(json!({"code": "print('hi')"})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("language"));
    }

    #[tokio::test]
    async fn test_run_code_tool_missing_code() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMRunCodeTool::new(client);
        let result = tool.execute(json!({"language": "python"})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("code"));
    }

    #[tokio::test]
    async fn test_run_code_tool_unsupported_language() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMRunCodeTool::new(client);
        let result = tool
            .execute(json!({"language": "brainfuck", "code": "+++[-]"}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("unsupported"));
    }

    #[tokio::test]
    async fn test_checkpoint_fork_tool_missing_action() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMCheckpointForkTool::new(client);
        let result = tool.execute(json!({})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("action"));
    }

    #[tokio::test]
    async fn test_checkpoint_fork_tool_fork_missing_checkpoint_id() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMCheckpointForkTool::new(client);
        let result = tool.execute(json!({"action": "fork"})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("checkpoint_id"));
    }

    #[tokio::test]
    async fn test_checkpoint_fork_tool_unsupported_action() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMCheckpointForkTool::new(client);
        let result = tool.execute(json!({"action": "invalid"})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("unsupported"));
    }

    #[test]
    fn test_tool_debug() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let tool = ChronoVMExecTool::new(client);
        let debug_str = format!("{tool:?}");
        assert!(debug_str.contains("ChronoVMExecTool"));
    }

    #[test]
    fn test_exec_command_builder() {
        // Test that the __AA_EXIT__ sentinel prefix is correctly defined.
        assert_eq!(AA_EXIT_PREFIX, "__AA_EXIT__:");
        assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
    }

    #[tokio::test]
    async fn test_client_edge_url_construction() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        let url = client.edge_url("/sandbox-123/exec");
        assert!(url.contains("edge/v1/sandboxes"));
        assert!(url.contains("sandbox-123/exec"));
    }

    #[tokio::test]
    async fn test_client_vm_id_lifecycle() {
        let client = ChronoVMSandboxClient::new(ChronoVMConfig::new(
            "http://test.local",
            "key",
        ))
        .unwrap();
        assert!(client.vm_id().is_none());

        // Set a vm_id manually to test lifecycle.
        if let Ok(mut guard) = client.slot.write() {
            guard.vm_id = Some("test-vm-123".to_string());
        }
        assert_eq!(client.vm_id(), Some("test-vm-123".to_string()));
    }

    #[tokio::test]
    async fn test_tool_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ChronoVMSandboxClient>();
        assert_send_sync::<ChronoVMExecTool>();
        assert_send_sync::<ChronoVMRunCodeTool>();
        assert_send_sync::<ChronoVMCheckpointForkTool>();
    }

    #[tokio::test]
    async fn test_trait_object_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Box<dyn ToolT>>();
    }

    #[test]
    fn test_config_constants() {
        assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
        assert_eq!(API_KEY_ENV, "CHRONOVM_API_KEY");
        assert_eq!(BASE_URL_ENV, "CHRONOVM_BASE_URL");
        assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
    }
}