use openhuman_chronovm_sandbox::{
    ChronoVmOpenHumanSandbox, Error, OffloadReason, OpenHumanSandbox, SkillSandboxSpec,
};

/// Full lifecycle: create -> upload -> exec -> download -> checkpoint ->
/// parallel 2x CoW fork -> exec on forks -> sleep/wake -> destroy.
///
/// Run with: `CHRONOVM_API_KEY=<key> cargo test --test live_e2e -- --ignored`
#[tokio::test]
#[ignore]
async fn live_openhuman_full_skill_lifecycle() {
    let sandbox = ChronoVmOpenHumanSandbox::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("sandbox");

    let result = async {
        let spec = SkillSandboxSpec {
            name: "openhuman-e2e-trial".to_string(),
            template: "coding-agent".to_string(),
            vcpus: 2,
            mem_mib: 2048,
            reason: OffloadReason::UntrustedSkill,
        };
        sandbox.create_skill_sandbox(&spec).await?;

        // Upload a skill payload.
        let payload = b"print('openhuman skill ok')\n";
        sandbox
            .upload_file("openhuman-e2e-trial", "/workspace/skill.py", payload)
            .await?;

        // Download it back.
        let downloaded = sandbox
            .download_file("openhuman-e2e-trial", "/workspace/skill.py")
            .await?;
        assert_eq!(downloaded, payload);

        // Execute the skill.
        let outcome = sandbox
            .run_skill(
                "openhuman-e2e-trial",
                "echo openhuman-e2e && uname -r",
                Some("/workspace"),
                Some(30),
            )
            .await?;
        assert!(outcome.is_success());
        assert!(
            outcome
                .trimmed_stdout_lines()
                .lines()
                .any(|l| l.trim() == "openhuman-e2e"),
            "expected marker line in stdout: {:?}",
            outcome.stdout
        );

        // Checkpoint (Merkle CoW).
        let ckpt_id = sandbox.checkpoint("openhuman-e2e-trial").await?;
        assert!(!ckpt_id.is_empty());
        assert_eq!(
            sandbox.last_checkpoint_id("openhuman-e2e-trial").await.as_deref(),
            Some(ckpt_id.as_str())
        );

        // Parallel 2x CoW fanout: each fork inherits the uploaded skill.
        let trial_names = vec![
            "openhuman-e2e-fork-1".to_string(),
            "openhuman-e2e-fork-2".to_string(),
        ];
        let mut set = sandbox.fanout_parallel(
            &ckpt_id,
            &trial_names,
            "cat /workspace/skill.py",
            2,
            2048,
            Some(30),
        );
        let mut success_count = 0;
        while let Some(branch) = set.join_next().await {
            let branch_outcome = branch.expect("branch task");
            assert!(
                branch_outcome.is_success(),
                "branch {} failed: {:?}",
                branch_outcome.trial_name,
                branch_outcome.error
            );
            let stdout = branch_outcome
                .outcome
                .as_ref()
                .expect("outcome")
                .trimmed_stdout_lines();
            assert!(stdout.contains("openhuman skill ok"), "unexpected fork stdout: {stdout}");
            success_count += 1;
        }
        assert_eq!(success_count, 2);

        // Park the parent at $0/hr, then wake it.
        sandbox.sleep("openhuman-e2e-trial").await?;
        sandbox.wake("openhuman-e2e-trial").await?;

        // Destroy everything.
        for trial in [
            "openhuman-e2e-trial",
            "openhuman-e2e-fork-1",
            "openhuman-e2e-fork-2",
        ] {
            sandbox.destroy(trial).await?;
        }

        Ok::<(), Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = sandbox.teardown_all().await;
    result.expect("live lifecycle");
}

/// Destroying an unknown trial must be idempotent (no error).
#[tokio::test]
#[ignore]
async fn live_openhuman_idempotent_destroy_unknown_trial() {
    let sandbox = ChronoVmOpenHumanSandbox::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("sandbox");

    let result = sandbox.destroy("openhuman-does-not-exist").await;
    let _ = sandbox.teardown_all().await;
    assert!(result.is_ok());
}