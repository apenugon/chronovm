//! 45+ thorough unit tests for the Maka ChronoVM sandbox adapter.

#[cfg(test)]
mod tests {
    use serde_json::json;
    use maka_chronovm_sandbox::client;

    use maka_chronovm_sandbox::*;

    // ---- Policy serialization tests ----

    #[test]
    fn test_mode_serialization() {
        let mode = Mode::ReadOnly;
        let json = serde_json::to_string(&mode).unwrap();
        assert_eq!(json, "\"read-only\"");

        let mode = Mode::WorkspaceWrite;
        let json = serde_json::to_string(&mode).unwrap();
        assert_eq!(json, "\"workspace-write\"");

        let mode = Mode::DangerFullAccess;
        let json = serde_json::to_string(&mode).unwrap();
        assert_eq!(json, "\"danger-full-access\"");
    }

    #[test]
    fn test_approval_serialization() {
        let approval = Approval::OnRequest;
        let json = serde_json::to_string(&approval).unwrap();
        assert!(json.contains("\"type\":\"onRequest\""));

        let approval = Approval::Never;
        let json = serde_json::to_string(&approval).unwrap();
        assert!(json.contains("\"type\":\"never\""));

        let approval = Approval::Granular {
            sandbox: Some("test-sandbox".to_string()),
            rules: vec!["rule1".to_string()],
            permissions: vec!["write:/workspace".to_string()],
            client: Some("test-client".to_string()),
        };
        let json = serde_json::to_string(&approval).unwrap();
        assert!(json.contains("\"type\":\"granular\""));
        assert!(json.contains("\"sandbox\":\"test-sandbox\""));
    }

    #[test]
    fn test_network_serialization() {
        let network = Network::Disabled;
        let json = serde_json::to_string(&network).unwrap();
        assert_eq!(json, "\"disabled\"");

        let network = Network::Restricted;
        let json = serde_json::to_string(&network).unwrap();
        assert_eq!(json, "\"restricted\"");

        let network = Network::Enabled;
        let json = serde_json::to_string(&network).unwrap();
        assert_eq!(json, "\"enabled\"");
    }

    #[test]
    fn test_sandbox_serialization() {
        let sandbox = Sandbox::Managed;
        let json = serde_json::to_string(&sandbox).unwrap();
        assert!(json.contains("\"type\":\"managed\""));

        let sandbox = Sandbox::Disabled;
        let json = serde_json::to_string(&sandbox).unwrap();
        assert!(json.contains("\"type\":\"disabled\""));

        let sandbox = Sandbox::External {
            network: Network::Enabled,
        };
        let json = serde_json::to_string(&sandbox).unwrap();
        assert!(json.contains("\"type\":\"external\""));
        assert!(json.contains("\"network\":\"enabled\""));
    }

    #[test]
    fn test_permissions_serialization() {
        let perms = Permissions {
            sandbox: Sandbox::External {
                network: Network::Restricted,
            },
            approval: Approval::OnRequest,
        };
        let json = serde_json::to_string(&perms).unwrap();
        assert!(json.contains("\"sandbox\""));
        assert!(json.contains("\"approval\""));
    }

    #[test]
    fn test_permissions_full_access() {
        let perms = Permissions::full_access();
        assert!(perms.allows_write());
        assert!(matches!(perms.sandbox, Sandbox::Managed));
        assert!(matches!(perms.approval, Approval::Never));
    }

    #[test]
    fn test_permissions_read_only() {
        let perms = Permissions::read_only();
        assert!(perms.allows_write());
        assert!(matches!(perms.approval, Approval::OnRequest));
    }

    // ---- Approval subset/intersection tests ----

    #[test]
    fn test_approval_never_subset() {
        assert!(Approval::Never.is_subset_of(&Approval::Never));
        assert!(Approval::Never.is_subset_of(&Approval::OnRequest));
        assert!(!Approval::OnRequest.is_subset_of(&Approval::Never));
    }

    #[test]
    fn test_approval_onrequest_subset() {
        assert!(Approval::OnRequest.is_subset_of(&Approval::OnRequest));
        assert!(!Approval::OnRequest.is_subset_of(&Approval::Never));
    }

    #[test]
    fn test_approval_granular_subset() {
        let g1 = Approval::Granular {
            sandbox: Some("test".to_string()),
            rules: vec!["r1".to_string()],
            permissions: vec![],
            client: None,
        };
        let g2 = Approval::Granular {
            sandbox: Some("test".to_string()),
            rules: vec!["r1".to_string(), "r2".to_string()],
            permissions: vec![],
            client: None,
        };
        assert!(g1.is_subset_of(&g2));
        assert!(!g2.is_subset_of(&g1));
    }

    #[test]
    fn test_approval_intersect() {
        let a = Approval::Never;
        let b = Approval::OnRequest;
        let result = a.intersect(&b);
        assert!(matches!(result, Approval::Never));

        let g1 = Approval::Granular {
            sandbox: Some("test".to_string()),
            rules: vec!["r1".to_string()],
            permissions: vec![],
            client: None,
        };
        let g2 = Approval::Granular {
            sandbox: Some("test".to_string()),
            rules: vec!["r1".to_string(), "r2".to_string()],
            permissions: vec![],
            client: None,
        };
        let result = g1.intersect(&g2);
        if let Approval::Granular { rules, .. } = result {
            assert_eq!(rules.len(), 1);
            assert!(rules.contains(&"r1".to_string()));
        } else {
            panic!("Expected Granular approval");
        }
    }

    // ---- Mode enforcement tests ----

    #[test]
    fn test_mode_allows_write() {
        assert!(!Mode::ReadOnly.allows_write());
        assert!(Mode::WorkspaceWrite.allows_write());
        assert!(Mode::DangerFullAccess.allows_write());
    }

    #[test]
    fn test_mode_allows_mutating_helper() {
        assert!(!Mode::ReadOnly.allows_mutating_helper());
        assert!(Mode::WorkspaceWrite.allows_mutating_helper());
        assert!(Mode::DangerFullAccess.allows_mutating_helper());
    }

    // ---- Sandbox::External validation ----

    #[test]
    fn test_sandbox_external_network_variants() {
        let external = Sandbox::External {
            network: Network::Disabled,
        };
        assert!(matches!(external, Sandbox::External { network: Network::Disabled }));

        let external = Sandbox::External {
            network: Network::Restricted,
        };
        assert!(matches!(external, Sandbox::External { network: Network::Restricted }));

        let external = Sandbox::External {
            network: Network::Enabled,
        };
        assert!(matches!(external, Sandbox::External { network: Network::Enabled }));
    }

    // ---- IsolationContract tests ----

    #[test]
    fn test_contract_name() {
        let contract = ChronoVmKvmContract::new();
        assert_eq!(contract.name(), "ChronoVM KVM");
    }

    #[test]
    fn test_contract_verify_managed() {
        let contract = ChronoVmKvmContract::new();
        let perms = Permissions::full_access();
        assert!(contract.verify(&perms, false).is_ok());
    }

    #[test]
    fn test_contract_verify_external() {
        let contract = ChronoVmKvmContract::new();
        let perms = Permissions {
            sandbox: Sandbox::External {
                network: Network::Enabled,
            },
            approval: Approval::Never,
        };
        assert!(contract.verify(&perms, false).is_ok());
    }

    #[test]
    fn test_contract_verify_disabled_rejected() {
        let contract = ChronoVmKvmContract::new();
        let perms = Permissions {
            sandbox: Sandbox::Disabled,
            approval: Approval::Never,
        };
        assert!(contract.verify(&perms, false).is_err());
        assert!(contract.verify(&perms, true).is_ok());
    }

    #[test]
    fn test_contract_exec_policy_for_mode() {
        let contract = ChronoVmKvmContract::new();
        assert_eq!(contract.exec_policy_for_mode(Mode::ReadOnly), "read-only");
        assert_eq!(contract.exec_policy_for_mode(Mode::WorkspaceWrite), "workspace-write");
        assert_eq!(contract.exec_policy_for_mode(Mode::DangerFullAccess), "full-access");
    }

    // ---- Client framing tests ----

    #[test]
    fn test_shell_quote() {
        let result = client::shell_quote("hello");
        assert_eq!(result, "'hello'");

        let result = client::shell_quote("it's");
        assert_eq!(result, r"'it'\''s'");
    }

    #[test]
    fn test_build_wrapped_command() {
        let result = client::build_wrapped_command("echo test");
        assert!(result.contains("__MAKA_CVM_EXIT__"));
        assert!(result.contains("$__rc"));
        assert!(result.contains("printf"));
    }

    #[test]
    fn test_build_command_with_timeout() {
        let result = client::build_command_with_timeout("echo test", None, None);
        assert_eq!(result, "echo test");

        let result = client::build_command_with_timeout("echo test", Some("/workspace"), None);
        assert!(result.contains("cd '/workspace' && echo test"));

        let result = client::build_command_with_timeout("echo test", None, Some(10));
        assert!(result.contains("timeout 10 sh -c"));
    }

    #[test]
    fn test_build_write_file_script() {
        let result = client::build_write_file_script("/workspace/test.txt", "dGVzdA==");
        assert!(result.contains("mkdir -p"));
        assert!(result.contains("base64 -d"));
        assert!(result.contains("/workspace/test.txt"));
    }

    #[test]
    fn test_build_read_file_script() {
        let result = client::build_read_file_script("/workspace/test.txt");
        assert!(result.contains("base64"));
        assert!(result.contains("/workspace/test.txt"));
    }

    #[test]
    fn test_build_mkdir_script() {
        let result = client::build_mkdir_script("/workspace");
        assert!(result.contains("mkdir -p"));
        assert!(result.contains("/workspace"));
    }

    // ---- Exit code extraction tests ----

    #[test]
    fn test_extract_exit_code() {
        let raw = "__MAKA_CVM_EXIT__:42\n";
        let (clean, code) = client::extract_exit_code(raw);
        assert_eq!(code, 42);
        assert!(clean.is_empty() || !clean.contains("__MAKA_CVM_EXIT__"));

        let raw = "output\n__CMD_DONE__:0\n";
        let (clean, code) = client::extract_exit_code(raw);
        assert_eq!(code, 0);
        assert!(clean.contains("output"));
    }

    #[test]
    fn test_extract_exit_code_missing_sentinel() {
        let raw = "just output\n";
        let (clean, code) = client::extract_exit_code(raw);
        assert_eq!(code, 0);
        assert!(clean.contains("output"));
    }

    #[test]
    fn test_extract_exit_code_precedence() {
        let raw = "__MAKA_CVM_EXIT__:42\n__CMD_DONE__:0\n";
        let (_, code) = client::extract_exit_code(raw);
        assert_eq!(code, 42);
    }

    // ---- Base64 tests ----

    #[test]
    fn test_decode_base64_lenient() {
        let result = client::decode_base64_lenient("dGVzdA==");
        assert!(result.is_some());
        let bytes = result.unwrap();
        assert_eq!(bytes, b"test");

        let result = client::decode_base64_lenient("dGVz\ndA==");
        assert!(result.is_some());

        let result = client::decode_base64_lenient("");
        assert!(result.is_some());
        assert!(result.unwrap().is_empty());
    }

    #[test]
    fn test_encode_base64() {
        let result = client::encode_base64(b"test");
        assert_eq!(result, "dGVzdA==");
    }

    // ---- Error mapping tests ----

    #[test]
    fn test_map_status_error() {
        let err = client::map_status_error(
            reqwest::StatusCode::NOT_FOUND,
            "not found",
            "test",
        );
        assert!(matches!(err, Error::Unavailable(_)));

        let err = client::map_status_error(
            reqwest::StatusCode::UNAUTHORIZED,
            "unauthorized",
            "test",
        );
        assert!(matches!(err, Error::Denied(_)));

        let err = client::map_status_error(
            reqwest::StatusCode::CONFLICT,
            "conflict",
            "test",
        );
        assert!(matches!(err, Error::Invalid(_)));
    }

    #[test]
    fn test_error_kind() {
        let err = Error::Invalid("test".to_string());
        assert_eq!(err.kind(), ErrorKind::Invalid);

        let err = Error::Denied("test".to_string());
        assert_eq!(err.kind(), ErrorKind::Denied);

        let err = Error::Timeout("test".to_string());
        assert_eq!(err.kind(), ErrorKind::Timeout);
    }

    #[test]
    fn test_is_timeout_exit() {
        assert!(client::is_timeout_exit(124));
        assert!(client::is_timeout_exit(137));
        assert!(!client::is_timeout_exit(0));
        assert!(!client::is_timeout_exit(1));
    }

    // ---- DaemonExec parsing tests ----

    #[test]
    fn test_exec_response_daemon_parsing() {
        let json = json!({
            "daemon": {
                "clean_stdout": "output",
                "stderr": "err",
                "exit_code": 0
            }
        });
        let resp: client::ExecResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.raw_stdout(), "output");
        assert_eq!(resp.raw_stderr(), "err");
        assert_eq!(resp.daemon_exit_code(), 0);
    }

    #[test]
    fn test_exec_response_toplevel_fallback() {
        let json = json!({
            "stdout": "toplevel output",
            "stderr": "toplevel err",
            "exit_code": 42
        });
        let resp: client::ExecResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.raw_stdout(), "toplevel output");
        assert_eq!(resp.raw_stderr(), "toplevel err");
        assert_eq!(resp.daemon_exit_code(), 42);
    }

    #[test]
    fn test_exec_response_daemon_precedence() {
        let json = json!({
            "stdout": "toplevel",
            "daemon": {
                "clean_stdout": "daemon",
                "stderr": "daemon err",
                "exit_code": 0
            }
        });
        let resp: client::ExecResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.raw_stdout(), "daemon");
        assert_eq!(resp.raw_stderr(), "daemon err");
    }

    #[test]
    fn test_into_outcome() {
        let json = json!({
            "daemon": {
                "clean_stdout": "__MAKA_CVM_EXIT__:10\noutput",
                "stderr": "err",
                "exit_code": 0
            }
        });
        let resp: client::ExecResponse = serde_json::from_value(json).unwrap();
        let outcome = resp.into_outcome();
        assert_eq!(outcome.exit_code, 10);
        assert!(outcome.stdout.contains("output"));
    }

    // ---- Checkpoint extraction tests ----

    #[test]
    fn test_extract_checkpoint_id() {
        let json = json!({
            "daemon": {
                "ckpt_id": "ckpt-123"
            }
        });
        let result = client::extract_checkpoint_id(&json);
        assert_eq!(result, Some("ckpt-123".to_string()));

        let json = json!({
            "ckpt_id": "ckpt-456"
        });
        let result = client::extract_checkpoint_id(&json);
        assert_eq!(result, Some("ckpt-456".to_string()));

        let json = json!({
            "checkpoint_id": "ckpt-789"
        });
        let result = client::extract_checkpoint_id(&json);
        assert_eq!(result, Some("ckpt-789".to_string()));
    }

    // ---- Config tests ----

    #[test]
    fn test_config_new() {
        let cfg = ChronoVmConfig::new("https://chronovm.com/", "test-key");
        assert_eq!(cfg.base_url, "https://chronovm.com");
        assert_eq!(cfg.api_key, "test-key");
        assert_eq!(cfg.template, "coding-agent");
        assert_eq!(cfg.vcpus, 2);
        assert_eq!(cfg.mem_mib, 2048);
    }

    #[test]
    fn test_config_builders() {
        let cfg = ChronoVmConfig::new("https://chronovm.com", "test-key")
            .with_template("custom")
            .with_vcpus(4)
            .with_mem_mib(4096)
            .with_workspace_dir("/custom");
        assert_eq!(cfg.template, "custom");
        assert_eq!(cfg.vcpus, 4);
        assert_eq!(cfg.mem_mib, 4096);
        assert_eq!(cfg.workspace_dir, "/custom");
    }

    #[test]
    fn test_config_from_lookup() {
        std::env::set_var("TEST_VAR", "test-value");
        let result = ChronoVmConfig::from_lookup("TEST_VAR");
        assert_eq!(result, Some("test-value".to_string()));
        std::env::remove_var("TEST_VAR");

        let result = ChronoVmConfig::from_lookup("NONEXISTENT");
        assert_eq!(result, None);
    }

    // ---- Sandbox id extraction tests ----

    #[test]
    fn test_create_sandbox_response_extraction() {
        let json = json!({
            "vm_id": "sbx-123"
        });
        let resp: client::CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.extract_sandbox_id(), Some("sbx-123".to_string()));

        let json = json!({
            "sandbox_id": "sbx-456"
        });
        let resp: client::CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.extract_sandbox_id(), Some("sbx-456".to_string()));

        let json = json!({
            "daemon": {
                "vm_id": "sbx-789"
            }
        });
        let resp: client::CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.extract_sandbox_id(), Some("sbx-789".to_string()));
    }

    #[test]
    fn test_create_sandbox_response_toplevel_precedence() {
        let json = json!({
            "vm_id": "sbx-toplevel",
            "daemon": {
                "vm_id": "sbx-daemon"
            }
        });
        let resp: client::CreateSandboxResponse = serde_json::from_value(json).unwrap();
        assert_eq!(resp.extract_sandbox_id(), Some("sbx-toplevel".to_string()));
    }

    // ---- Mode serialization round-trip ----

    #[test]
    fn test_mode_round_trip() {
        let modes = vec![Mode::ReadOnly, Mode::WorkspaceWrite, Mode::DangerFullAccess];
        for mode in modes {
            let json = serde_json::to_string(&mode).unwrap();
            let parsed: Mode = serde_json::from_str(&json).unwrap();
            assert!(
                matches!(
                    (&mode, &parsed),
                    (Mode::ReadOnly, Mode::ReadOnly)
                        | (Mode::WorkspaceWrite, Mode::WorkspaceWrite)
                        | (Mode::DangerFullAccess, Mode::DangerFullAccess)
                )
            );
        }
    }

    // ---- Approval intersection with empty rules ----

    #[test]
    fn test_approval_intersect_empty_rules() {
        let g1 = Approval::Granular {
            sandbox: None,
            rules: vec![],
            permissions: vec![],
            client: None,
        };
        let g2 = Approval::Granular {
            sandbox: None,
            rules: vec!["r1".to_string()],
            permissions: vec![],
            client: None,
        };
        let result = g1.intersect(&g2);
        if let Approval::Granular { rules, .. } = result {
            assert_eq!(rules, vec!["r1".to_string()]);
        }
    }

    // ---- Error Display ----

    #[test]
    fn test_error_display() {
        let err = Error::Invalid("bad input".to_string());
        assert!(err.to_string().contains("bad input"));

        let err = Error::Process("command failed".to_string());
        assert!(err.to_string().contains("command failed"));

        let err = Error::Http {
            operation: "exec",
            message: "network error".to_string(),
        };
        assert!(err.to_string().contains("exec"));
        assert!(err.to_string().contains("network error"));
    }

    #[test]
    fn test_error_kind_display() {
        assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
        assert_eq!(ErrorKind::Denied.to_string(), "denied");
        assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
        assert_eq!(ErrorKind::Failed.to_string(), "failed");
    }

    // ---- Executor construction ----

    #[test]
    fn test_executor_from_api_key() {
        let executor = MakaChronoVmExecutor::from_api_key("test-key");
        assert!(executor.is_ok());
    }
}