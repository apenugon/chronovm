use moli_chronovm_profile::{
    ChronoVmMoliHost, ChronoVmEngine, MoliKvmProfileHost, RenderMode,
    ProfileSpec, CookieJarEntry,
};

#[tokio::test]
#[ignore]
async fn live_moli_profile_full_lifecycle() {
    let host = ChronoVmMoliHost::arc(
        ChronoVmEngine::from_api_key(
            std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
        )
        .expect("engine"),
    );

    let result = async {
        // Launch an isolated browser profile.
        let spec = ProfileSpec {
            profile_name: "moli-e2e-profile".to_string(),
            template: "coding-agent".to_string(),
            render_mode: RenderMode::StructureFirst,
            vcpus: 2,
            mem_mib: 2048,
            cdp_port: 9222,
        };
        host.launch_profile(&spec).await?;

        // Sync cookies into the profile.
        let cookies = vec![
            CookieJarEntry {
                domain: "example.com".to_string(),
                name: "session".to_string(),
                value: "e2e-token".to_string(),
                secure: true,
                http_only: false,
            },
            CookieJarEntry {
                domain: "test.com".to_string(),
                name: "auth".to_string(),
                value: "cookie-value".to_string(),
                secure: false,
                http_only: true,
            },
        ];
        host.sync_cookies("moli-e2e-profile", &cookies).await?;

        // Read cookies back.
        let retrieved = host.read_cookies("moli-e2e-profile").await?;
        assert_eq!(retrieved.len(), 2);
        assert_eq!(retrieved[0].domain, "example.com");
        assert_eq!(retrieved[0].name, "session");
        assert!(retrieved[0].secure);
        assert!(!retrieved[0].http_only);

        // Run a CDP automation script with cwd.
        let outcome = host
            .run_cdp_script(
                "moli-e2e-profile",
                "echo 'CDP script executed successfully'",
                Some("/workspace"),
                Some(60),
            )
            .await?;
        assert!(outcome.is_success());
        assert_eq!(outcome.exit_code, 0);
        assert!(outcome.stdout.contains("CDP script executed"));

        // Capture a profile checkpoint.
        let checkpoint = host
            .capture_profile_checkpoint("moli-e2e-profile")
            .await?;
        assert_eq!(checkpoint.profile_name, "moli-e2e-profile");
        assert!(!checkpoint.ckpt_id.is_empty());
        assert_eq!(checkpoint.render_mode, RenderMode::StructureFirst);

        // Fork a profile from the checkpoint.
        let forked_sandbox_id = host
            .fork_profile(
                &checkpoint.ckpt_id,
                "moli-e2e-fork",
                2,
                2048,
            )
            .await?;
        assert!(!forked_sandbox_id.is_empty());

        // Verify cookies can be read from the fork.
        let forked_cookies = host.read_cookies("moli-e2e-fork").await?;
        assert_eq!(forked_cookies.len(), 2);

        // Sleep the profile at $0/hr.
        host.sleep_profile("moli-e2e-profile").await?;

        // Wake the profile.
        host.wake_profile("moli-e2e-profile").await?;

        // Destroy the profile.
        host.destroy_profile("moli-e2e-profile").await?;

        // Destroy the fork.
        host.destroy_profile("moli-e2e-fork").await?;

        Ok::<(), moli_chronovm_profile::Error>(())
    }
    .await;

    let _ = host.engine().destroy_all_sandboxes().await;
    result.expect("live lifecycle");
}

#[tokio::test]
#[ignore]
async fn live_moli_parallel_profile_fanout() {
    let host = ChronoVmMoliHost::arc(
        ChronoVmEngine::from_api_key(
            std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
        )
        .expect("engine"),
    );

    let result = async {
        // Launch a base profile to checkpoint.
        let spec = ProfileSpec {
            profile_name: "moli-fanout-base".to_string(),
            template: "coding-agent".to_string(),
            render_mode: RenderMode::StructureFirst,
            vcpus: 2,
            mem_mib: 2048,
            cdp_port: 9222,
        };
        host.launch_profile(&spec).await?;

        // Sync some cookies to the base profile.
        let cookies = vec![CookieJarEntry {
            domain: "shared.com".to_string(),
            name: "token".to_string(),
            value: "fanout-base".to_string(),
            secure: true,
            http_only: false,
        }];
        host.sync_cookies("moli-fanout-base", &cookies).await?;

        // Capture checkpoint from base profile.
        let checkpoint = host
            .capture_profile_checkpoint("moli-fanout-base")
            .await?;

        // Run parallel fanout: 2 branches from the same checkpoint.
        let tasks = vec![
            ("moli-branch-1", "echo 'branch 1 executed'"),
            ("moli-branch-2", "echo 'branch 2 executed'"),
        ];

        let outcomes = host
            .run_parallel_profile_fanout(&checkpoint.ckpt_id, &tasks)
            .await?;

        assert_eq!(outcomes.len(), 2);

        // All branches should have succeeded.
        for outcome in &outcomes {
            assert!(outcome.is_success());
            assert_eq!(outcome.exit_code, 0);
            assert!(outcome.stdout.contains("branch"));
        }

        // Verify that branch names match.
        let mut branch_names: Vec<String> = outcomes
            .iter()
            .map(|o| o.profile_name.clone())
            .collect();
        branch_names.sort();
        assert_eq!(branch_names, vec!["moli-branch-1", "moli-branch-2"]);

        // Cleanup: destroy base profile.
        host.destroy_profile("moli-fanout-base").await?;

        Ok::<(), moli_chronovm_profile::Error>(())
    }
    .await;

    let _ = host.engine().destroy_all_sandboxes().await;
    result.expect("parallel fanout");
}

#[tokio::test]
#[ignore]
async fn live_moli_idempotent_destroy_unknown_profile() {
    let host = ChronoVmMoliHost::arc(
        ChronoVmEngine::from_api_key(
            std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
        )
        .expect("engine"),
    );

    // Destroy a profile that doesn't exist (should succeed idempotently).
    let result = host.destroy_profile("does-not-exist").await;

    let _ = host.engine().destroy_all_sandboxes().await;
    assert!(result.is_ok());
}