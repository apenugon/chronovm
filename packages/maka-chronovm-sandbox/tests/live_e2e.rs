//! Live E2E tests for the Maka ChronoVM sandbox adapter (run with real ChronoVM Edge).
//!
//! These tests are marked `#[ignore]` by default and require a real `CHRONOVM_API_KEY`
//! to run. To execute them:
//!
//! ```bash
//! export CHRONOVM_API_KEY="your-key"
//! cargo test -- --ignored
//! ```

#[cfg(test)]
mod live_tests {
    use maka_chronovm_sandbox::*;

    /// Full lifecycle test: prepare -> write -> read -> exec with cwd -> checkpoint -> fork -> read on fork -> sleep -> wake -> cleanup
    #[tokio::test]
    #[ignore]
    async fn test_full_lifecycle() {
        let executor = MakaChronoVmExecutor::from_env()
            .expect("CHRONOVM_API_KEY must be set for live E2E tests");

        let session_name = "e2e-test-session";
        let perms = Permissions {
            sandbox: Sandbox::External {
                network: Network::Enabled,
            },
            approval: Approval::Never,
        };

        // 1. Prepare session
        let prepare_req = PrepareSessionRequest {
            name: session_name.to_string(),
            permissions: perms.clone(),
            mode: Mode::WorkspaceWrite,
            template: None,
            vcpus: None,
            mem_mib: None,
        };

        let prepare_result = executor
            .prepare_session(Mode::WorkspaceWrite, &perms, &prepare_req)
            .await
            .expect("prepare_session should succeed");

        assert_eq!(prepare_result.name, session_name);
        assert!(!prepare_result.sandbox_id.is_empty());

        // 2. Write a file
        let write_req = WriteFileRequest {
            session_name: session_name.to_string(),
            path: "/workspace/test.txt".to_string(),
            content: b"Hello, Maka!".to_vec(),
        };

        executor
            .write_file(Mode::WorkspaceWrite, &write_req)
            .await
            .expect("write_file should succeed");

        // 3. Read the file back
        let read_req = ReadFileRequest {
            session_name: session_name.to_string(),
            path: "/workspace/test.txt".to_string(),
        };

        let read_result = executor
            .read_file(&read_req)
            .await
            .expect("read_file should succeed");

        assert_eq!(read_result.content, b"Hello, Maka!");

        // 4. Execute a command with cwd
        let exec_req = ExecRequest {
            session_name: session_name.to_string(),
            command: "pwd".to_string(),
            cwd: Some("/workspace".to_string()),
            timeout_secs: Some(30),
        };

        let exec_result = executor
            .exec_with_policy(Mode::WorkspaceWrite, &exec_req)
            .await
            .expect("exec_with_policy should succeed");

        assert_eq!(exec_result.exit_code, 0);
        assert!(exec_result.stdout.contains("/workspace"));

        // 5. Checkpoint the session
        let checkpoint_req = CheckpointRequest {
            session_name: session_name.to_string(),
        };

        let checkpoint_result = executor
            .checkpoint(&checkpoint_req)
            .await
            .expect("checkpoint should succeed");

        assert!(!checkpoint_result.ckpt_id.is_empty());

        // 6. Fork from the checkpoint
        let fork_req = ForkSessionRequest {
            ckpt_id: checkpoint_result.ckpt_id.clone(),
            new_session_name: "e2e-forked-session".to_string(),
            vcpus: None,
            mem_mib: None,
        };

        let fork_result = executor
            .fork_session(&fork_req)
            .await
            .expect("fork_session should succeed");

        assert_eq!(fork_result.session_name, "e2e-forked-session");
        assert!(!fork_result.sandbox_id.is_empty());

        // 7. Read the file on the fork (should be present)
        let read_fork_req = ReadFileRequest {
            session_name: "e2e-forked-session".to_string(),
            path: "/workspace/test.txt".to_string(),
        };

        let read_fork_result = executor
            .read_file(&read_fork_req)
            .await
            .expect("read_file on fork should succeed");

        assert_eq!(read_fork_result.content, b"Hello, Maka!");

        // 8. Sleep the session
        executor
            .sleep(session_name)
            .await
            .expect("sleep should succeed");

        // 9. Wake the session
        executor
            .wake(session_name)
            .await
            .expect("wake should succeed");

        // 10. Cleanup both sessions
        let receipt = executor.cleanup(session_name).await.expect("cleanup should succeed");
        assert!(receipt.success);

        let fork_receipt = executor
            .cleanup("e2e-forked-session")
            .await
            .expect("cleanup fork should succeed");
        assert!(fork_receipt.success);
    }

    /// Idempotent cleanup test: destroy a session that doesn't exist (or is already destroyed)
    #[tokio::test]
    #[ignore]
    async fn test_idempotent_cleanup() {
        let executor = MakaChronoVmExecutor::from_env()
            .expect("CHRONOVM_API_KEY must be set for live E2E tests");

        // Cleanup a non-existent session (should succeed, treating 404 as idempotent)
        let receipt = executor
            .cleanup("nonexistent-session")
            .await
            .expect("cleanup should succeed even for nonexistent session");

        assert!(receipt.success);
    }

    /// Read-only mode test: verify that write_file is rejected in read-only mode
    #[tokio::test]
    #[ignore]
    async fn test_readonly_mode_enforcement() {
        let executor = MakaChronoVmExecutor::from_env()
            .expect("CHRONOVM_API_KEY must be set for live E2E tests");

        let session_name = "e2e-readonly-session";
        let perms = Permissions {
            sandbox: Sandbox::External {
                network: Network::Enabled,
            },
            approval: Approval::Never,
        };

        // Prepare session
        let prepare_req = PrepareSessionRequest {
            name: session_name.to_string(),
            permissions: perms.clone(),
            mode: Mode::ReadOnly,
            template: None,
            vcpus: None,
            mem_mib: None,
        };

        executor
            .prepare_session(Mode::ReadOnly, &perms, &prepare_req)
            .await
            .expect("prepare_session should succeed");

        // Try to write a file (should be rejected)
        let write_req = WriteFileRequest {
            session_name: session_name.to_string(),
            path: "/workspace/readonly-test.txt".to_string(),
            content: b"Should fail".to_vec(),
        };

        let result = executor.write_file(Mode::ReadOnly, &write_req).await;

        assert!(result.is_err());
        if let Err(Error::Denied(_)) = result {
            // Expected
        } else {
            panic!("Expected Error::Denied for read-only mode write attempt");
        }

        // Cleanup
        executor.cleanup(session_name).await.expect("cleanup should succeed");
    }

    /// Exec command timeout test
    #[tokio::test]
    #[ignore]
    async fn test_exec_timeout() {
        let executor = MakaChronoVmExecutor::from_env()
            .expect("CHRONOVM_API_KEY must be set for live E2E tests");

        let session_name = "e2e-timeout-session";
        let perms = Permissions {
            sandbox: Sandbox::External {
                network: Network::Enabled,
            },
            approval: Approval::Never,
        };

        // Prepare session
        let prepare_req = PrepareSessionRequest {
            name: session_name.to_string(),
            permissions: perms.clone(),
            mode: Mode::WorkspaceWrite,
            template: None,
            vcpus: None,
            mem_mib: None,
        };

        executor
            .prepare_session(Mode::WorkspaceWrite, &perms, &prepare_req)
            .await
            .expect("prepare_session should succeed");

        // Run a command with a very short timeout (should timeout)
        let exec_req = ExecRequest {
            session_name: session_name.to_string(),
            command: "sleep 10".to_string(),
            cwd: None,
            timeout_secs: Some(2),
        };

        let result = executor.exec_with_policy(Mode::WorkspaceWrite, &exec_req).await;

        assert!(result.is_err());
        if let Err(Error::Process(_)) = result {
            // Expected: timeout should be reported as a process failure
        } else {
            panic!("Expected Error::Process for timeout");
        }

        // Cleanup
        executor.cleanup(session_name).await.expect("cleanup should succeed");
    }

    /// Full cleanup_all test: create multiple sessions and destroy them all
    #[tokio::test]
    #[ignore]
    async fn test_cleanup_all_sessions() {
        let executor = MakaChronoVmExecutor::from_env()
            .expect("CHRONOVM_API_KEY must be set for live E2E tests");

        let perms = Permissions {
            sandbox: Sandbox::External {
                network: Network::Enabled,
            },
            approval: Approval::Never,
        };

        // Create 3 sessions
        for i in 0..3 {
            let session_name = format!("e2e-multi-session-{}", i);
            let prepare_req = PrepareSessionRequest {
                name: session_name.clone(),
                permissions: perms.clone(),
                mode: Mode::WorkspaceWrite,
                template: None,
                vcpus: None,
                mem_mib: None,
            };

            executor
                .prepare_session(Mode::WorkspaceWrite, &perms, &prepare_req)
                .await
                .expect("prepare_session should succeed");
        }

        // Cleanup all
        executor
            .cleanup_all()
            .await
            .expect("cleanup_all should succeed");
    }
}