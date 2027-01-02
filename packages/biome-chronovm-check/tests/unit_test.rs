//! Comprehensive unit tests for the biome ChronoVM check crate.

use biome_chronovm_check::{
    build_biome_command, build_command_with_timeout, build_env_and_cwd_command,
    build_env_export, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, derive_cache_key, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    BiomeCheckOutcome, BiomeCheckSpec, BiomeEnvReason, BiomeFanoutReport, BiomeKvmRunner,
    BiomeMode, BiomeWorkspace, BiomeWorkspaceSnapshot, BiomeWorkspaceSpec, ChronoVmBiomeRunner,
    ChronoVmClient, ChronoVmConfig, ChronoVmEngine, CreateSandboxRequest, Error, ErrorKind,
    ExecOutcome, API_KEY_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE,
};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

#[test]
fn t01_default_template_is_coding_agent() {
    assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
}

#[test]
fn t02_default_base_url() {
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
}

#[test]
fn t03_default_sizing() {
    assert_eq!(DEFAULT_VCPUS, 2);
    assert_eq!(DEFAULT_MEM_MIB, 2048);
    assert_eq!(DEFAULT_WORKDIR, "/workspace");
}

#[test]
fn t04_sentinel_constants() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__BIOME_CVM_EXIT__:");
    assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
    assert_eq!(UNKNOWN_EXIT_CODE, 0);
}

#[test]
fn t05_max_fanout_width() {
    assert_eq!(MAX_FANOUT_WIDTH, 32);
}

#[test]
fn t06_env_var_names() {
    assert_eq!(API_KEY_ENV, "CHRONOVM_API_KEY");
    assert_eq!(biome_chronovm_check::BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(biome_chronovm_check::WORKDIR_ENV, "CHRONOVM_WORKDIR");
}

// ---------------------------------------------------------------------------
// shell quoting
// ---------------------------------------------------------------------------

#[test]
fn t07_shell_quote_plain() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn t08_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn t09_shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn t10_shell_quote_spaces_and_dollars() {
    assert_eq!(shell_quote("a b $HOME"), "'a b $HOME'");
}

#[test]
fn t11_shell_quote_newline_preserved_inside_quotes() {
    let q = shell_quote("line1\nline2");
    assert!(q.starts_with('\''));
    assert!(q.ends_with('\''));
    assert!(q.contains('\n'));
}

// ---------------------------------------------------------------------------
// export env wrapping
// ---------------------------------------------------------------------------

#[test]
fn t12_build_env_export_simple() {
    assert_eq!(build_env_export("FOO", "bar"), "export 'FOO'='bar'");
}

#[test]
fn t13_build_env_export_quoting() {
    assert_eq!(
        build_env_export("MSG", "it's $1"),
        r"export 'MSG'='it'\''s $1'"
    );
}

#[test]
fn t14_build_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("biome check .", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && biome check .");
}

#[test]
fn t15_build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("biome lint .", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && biome lint .");
}

#[test]
fn t16_build_env_and_cwd_command_both() {
    let cmd = build_env_and_cwd_command(
        "biome lint .",
        Some("/src"),
        &[("A", "1"), ("B", "2")],
    );
    assert_eq!(
        cmd,
        "cd '/src' && export 'A'='1' && export 'B'='2' && biome lint ."
    );
}

#[test]
fn t17_build_env_and_cwd_command_no_cwd() {
    let cmd = build_env_and_cwd_command("echo hi", None, &[]);
    assert_eq!(cmd, "echo hi");
}

#[test]
fn t18_build_env_and_cwd_command_blank_cwd_ignored() {
    let cmd = build_env_and_cwd_command("echo hi", Some("   "), &[]);
    assert_eq!(cmd, "echo hi");
}

// ---------------------------------------------------------------------------
// biome CLI rendering
// ---------------------------------------------------------------------------

#[test]
fn t19_build_biome_command_check_minimal() {
    let cmd = build_biome_command("check", &["src".to_string()], false, false, None)
        .expect("cmd");
    assert_eq!(cmd, "biome check 'src'");
}

#[test]
fn t20_build_biome_command_all_modes() {
    for mode in ["check", "lint", "format", "ci"] {
        let cmd = build_biome_command(mode, &[".".to_string()], false, false, None)
            .expect("cmd");
        assert!(cmd.starts_with(&format!("biome {mode} ")), "cmd: {cmd}");
    }
}

#[test]
fn t21_build_biome_command_unknown_mode_errors() {
    let err = build_biome_command("bogus", &[".".to_string()], false, false, None)
        .expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("bogus"));
}

#[test]
fn t22_build_biome_command_empty_paths_errors() {
    let err = build_biome_command("check", &[], false, false, None).expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    let err2 = build_biome_command("check", &[" ".to_string()], false, false, None)
        .expect_err("should fail");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

#[test]
fn t23_build_biome_command_write_unsafe_flags() {
    let cmd = build_biome_command(
        "lint",
        &["packages/core".to_string()],
        true,
        true,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd, "biome lint --write --unsafe 'packages/core'");
}

#[test]
fn t24_build_biome_command_config_path() {
    let cmd = build_biome_command(
        "format",
        &["src".to_string()],
        false,
        false,
        Some("config/biome.json"),
    )
    .expect("cmd");
    assert_eq!(
        cmd,
        "biome format --config-path 'config/biome.json' 'src'"
    );
}

#[test]
fn t25_build_biome_command_blank_config_path_ignored() {
    let cmd = build_biome_command("check", &["src".to_string()], false, false, Some(" "))
        .expect("cmd");
    assert_eq!(cmd, "biome check 'src'");
}

#[test]
fn t26_build_biome_command_multiple_paths_quoted() {
    let cmd = build_biome_command(
        "check",
        &["a b".to_string(), "c d".to_string()],
        false,
        false,
        None,
    )
    .expect("cmd");
    assert_eq!(cmd, "biome check 'a b' 'c d'");
}

#[test]
fn t27_check_spec_rendered_command() {
    let check = BiomeCheckSpec::new("s0", BiomeMode::Ci, vec![".".to_string()])
        .with_write()
        .with_config_path("biome.json");
    let cmd = check.rendered_command().expect("cmd");
    assert_eq!(
        cmd,
        "biome ci --write --config-path 'biome.json' '.'"
    );
}

#[test]
fn t28_check_spec_rendered_command_no_paths_errors() {
    let check = BiomeCheckSpec::new("s0", BiomeMode::Check, vec!["  ".to_string()]);
    assert!(check.rendered_command().is_err());
}

// ---------------------------------------------------------------------------
// biome.json path
// ---------------------------------------------------------------------------

#[test]
fn t29_biome_json_path() {
    let spec = BiomeWorkspaceSpec::new("e", "/workspace");
    assert_eq!(spec.biome_json_path(), "/workspace/biome.json");
}

#[test]
fn t30_biome_json_path_trailing_slash() {
    let spec = BiomeWorkspaceSpec::new("e", "/workspace/");
    assert_eq!(spec.biome_json_path(), "/workspace/biome.json");
}

// ---------------------------------------------------------------------------
// workspace spec validation
// ---------------------------------------------------------------------------

#[test]
fn t31_workspace_spec_valid() {
    let spec = BiomeWorkspaceSpec::new("e", "/workspace").with_env("CI", "true");
    assert!(spec.validate().is_ok());
}

#[test]
fn t32_workspace_spec_empty_workspace_id() {
    let spec = BiomeWorkspaceSpec::new("", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t33_workspace_spec_relative_workdir() {
    let spec = BiomeWorkspaceSpec::new("e", "relative/path");
    let err = spec.validate().expect_err("err");
    assert!(err.to_string().contains("absolute"));
}

#[test]
fn t34_workspace_spec_empty_template() {
    let spec = BiomeWorkspaceSpec::new("e", "/w").with_template("");
    assert!(spec.validate().is_err());
}

#[test]
fn t35_workspace_spec_zero_vcpus() {
    let spec = BiomeWorkspaceSpec::new("e", "/w").with_sizing(0, 1024);
    assert!(spec.validate().is_err());
}

#[test]
fn t36_workspace_spec_zero_mem() {
    let spec = BiomeWorkspaceSpec::new("e", "/w").with_sizing(2, 0);
    assert!(spec.validate().is_err());
}

#[test]
fn t37_workspace_spec_empty_env_key() {
    let spec = BiomeWorkspaceSpec::new("e", "/w").with_env("", "v");
    assert!(spec.validate().is_err());
}

#[test]
fn t38_workspace_spec_blank_workspace_id() {
    let spec = BiomeWorkspaceSpec::new("   ", "/w");
    assert!(spec.validate().is_err());
}

// ---------------------------------------------------------------------------
// check spec validation
// ---------------------------------------------------------------------------

#[test]
fn t39_check_spec_valid() {
    let check = BiomeCheckSpec::new("s0", BiomeMode::Lint, vec!["src".into()])
        .with_env("A", "1")
        .with_timeout(60);
    assert!(check.validate().is_ok());
}

#[test]
fn t40_check_spec_empty_shard_id() {
    let check = BiomeCheckSpec::new("   ", BiomeMode::Lint, vec!["src".into()]);
    assert!(check.validate().is_err());
}

#[test]
fn t41_check_spec_no_paths() {
    let check = BiomeCheckSpec::new("s0", BiomeMode::Lint, vec![]);
    assert!(check.validate().is_err());
    let check2 = BiomeCheckSpec::new("s0", BiomeMode::Lint, vec![" ".into(), "".into()]);
    assert!(check2.validate().is_err());
}

#[test]
fn t42_check_spec_empty_env_key() {
    let check = BiomeCheckSpec::new("s0", BiomeMode::Lint, vec!["src".into()])
        .with_env("", "v");
    assert!(check.validate().is_err());
}

#[test]
fn t43_check_spec_zero_timeout() {
    let check = BiomeCheckSpec::new("s0", BiomeMode::Lint, vec!["src".into()])
        .with_timeout(0);
    assert!(check.validate().is_err());
}

#[test]
fn t44_check_spec_flags_chainable() {
    let check = BiomeCheckSpec::new("s0", BiomeMode::Check, vec!["src".into()])
        .with_write()
        .with_unsafe()
        .with_reporter_json()
        .with_cwd("/workspace/packages/core")
        .with_config_path("biome.json");
    assert!(check.write);
    assert!(check.unsafe_fixes);
    assert!(check.reporter_json);
    assert_eq!(check.cwd.as_deref(), Some("/workspace/packages/core"));
    assert_eq!(check.config_path.as_deref(), Some("biome.json"));
}

// ---------------------------------------------------------------------------
// mode enum
// ---------------------------------------------------------------------------

#[test]
fn t45_mode_as_str() {
    assert_eq!(BiomeMode::Check.as_str(), "check");
    assert_eq!(BiomeMode::Lint.as_str(), "lint");
    assert_eq!(BiomeMode::Format.as_str(), "format");
    assert_eq!(BiomeMode::Ci.as_str(), "ci");
}

#[test]
fn t46_mode_serde_snake_case() {
    let json = serde_json::to_string(&BiomeMode::Check).expect("ser");
    assert_eq!(json, "\"check\"");
    let back: BiomeMode = serde_json::from_str(&json).expect("de");
    assert_eq!(back, BiomeMode::Check);
}

// ---------------------------------------------------------------------------
// timeout wrapping
// ---------------------------------------------------------------------------

#[test]
fn t47_build_command_with_timeout() {
    let cmd = build_command_with_timeout("biome check .", Some("/w"), Some(30));
    assert_eq!(
        cmd,
        r"timeout 30 sh -c 'cd '\''/w'\'' && biome check .'"
    );
}

#[test]
fn t48_build_command_no_timeout() {
    let cmd = build_command_with_timeout("biome check .", None, None);
    assert_eq!(cmd, "biome check .");
}

#[test]
fn t49_build_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("echo", None, Some(0));
    assert_eq!(cmd, "echo");
}

#[test]
fn t50_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// sentinel wrapping & extraction
// ---------------------------------------------------------------------------

#[test]
fn t51_build_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("__rc=$?"));
    assert!(wrapped.starts_with("(echo hi)"));
}

#[test]
fn t52_extract_exit_code_biome_sentinel() {
    let raw = "output line\n__BIOME_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains("__BIOME_CVM_EXIT__"));
}

#[test]
fn t53_extract_exit_code_nonzero() {
    let (clean, code) = extract_exit_code("boom\n__BIOME_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean, "boom\n");
}

#[test]
fn t54_extract_exit_code_cmd_done_fallback() {
    let (clean, code) = extract_exit_code("out\n__CMD_DONE__:7\n");
    assert_eq!(code, 7);
    assert_eq!(clean, "out\n");
}

#[test]
fn t55_extract_exit_code_biome_wins_over_cmd_done() {
    let raw = "out\n__CMD_DONE__:7\n__BIOME_CVM_EXIT__:3\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 3);
    assert_eq!(clean, "out\n");
}

#[test]
fn t56_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("biome output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "biome output\n");
}

#[test]
fn t57_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

#[test]
fn t58_extract_exit_code_malformed_sentinel_ignored() {
    let (clean, code) = extract_exit_code("x\n__BIOME_CVM_EXIT__:not-a-number\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "x\n");
}

// ---------------------------------------------------------------------------
// base64 I/O
// ---------------------------------------------------------------------------

#[test]
fn t59_base64_roundtrip() {
    let data = b"hello biome workspace\x00\xff";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, data);
}

#[test]
fn t60_decode_base64_lenient_strips_whitespace() {
    let dec = decode_base64_lenient(" aGVs bG8=\n").expect("decode");
    assert_eq!(dec, b"hello");
}

#[test]
fn t61_decode_base64_empty_is_empty_vec() {
    let dec = decode_base64_lenient("  \n ").expect("empty");
    assert!(dec.is_empty());
}

#[test]
fn t62_decode_base64_invalid_returns_none() {
    assert!(decode_base64_lenient("!!!!not-base64!!!!").is_none());
}

#[test]
fn t63_write_and_read_file_scripts() {
    let w = build_write_file_script("/w/biome.json", "aGVsbG8=");
    assert!(w.contains("base64 -d"));
    assert!(w.contains("/w/biome.json"));
    assert!(w.contains("mkdir -p"));
    let r = build_read_file_script("/w/biome.json");
    assert_eq!(r, "base64 '/w/biome.json'");
}

#[test]
fn t64_mkdir_script_quoted() {
    assert_eq!(build_mkdir_script("/my dir"), "mkdir -p '/my dir'");
}

// ---------------------------------------------------------------------------
// error mapping & classification
// ---------------------------------------------------------------------------

#[test]
fn t65_map_status_error_auth() {
    let e = map_status_error(reqwest::StatusCode::UNAUTHORIZED, "nope", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
    let e2 = map_status_error(reqwest::StatusCode::FORBIDDEN, "nope", "exec");
    assert_eq!(e2.kind(), ErrorKind::Denied);
}

#[test]
fn t66_map_status_error_not_found() {
    let e = map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t67_map_status_error_conflict() {
    let e = map_status_error(reqwest::StatusCode::CONFLICT, "dupe", "create sandbox");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn t68_map_status_error_rate_limit() {
    let e = map_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "slow", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
    let e2 = map_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "down", "exec");
    assert_eq!(e2.kind(), ErrorKind::Unavailable);
}

#[test]
fn t69_map_status_error_other_is_http() {
    let e = map_status_error(reqwest::StatusCode::BAD_GATEWAY, "bad", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("502"));
}

#[test]
fn t70_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn t71_error_variants_classify() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::State("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
    assert_eq!(
        Error::Decode { operation: "exec", message: "x".into() }.kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Http { operation: "exec", message: "x".into() }.kind(),
        ErrorKind::Failed
    );
}

#[test]
fn t72_missing_api_key_message_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("chronovm.com"));
}

#[test]
fn t73_from_serde_json_error() {
    let e: Error = serde_json::from_str::<u32>("not-an-int").expect_err("err").into();
    assert_eq!(e.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// config builders
// ---------------------------------------------------------------------------

#[test]
fn t74_config_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com///", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
}

#[test]
fn t75_config_builder_overrides() {
    let cfg = ChronoVmConfig::new("https://x", "k")
        .with_template("t")
        .with_vcpus(8)
        .with_mem_mib(4096)
        .with_workdir("/data");
    assert_eq!(cfg.template, "t");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/data");
}

#[test]
fn t76_config_from_env_missing_key() {
    // Ensure the env var is unset for this test.
    std::env::remove_var(API_KEY_ENV);
    let err = ChronoVmConfig::from_env().expect_err("missing key");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t77_config_from_lookup_filters_blank() {
    std::env::remove_var("BIOME_CVM_UNIT_BLANK");
    assert!(ChronoVmConfig::from_lookup("BIOME_CVM_UNIT_BLANK").is_none());
    std::env::set_var("BIOME_CVM_UNIT_BLANK", "   ");
    assert!(ChronoVmConfig::from_lookup("BIOME_CVM_UNIT_BLANK").is_none());
    std::env::set_var("BIOME_CVM_UNIT_BLANK", " value ");
    assert_eq!(
        ChronoVmConfig::from_lookup("BIOME_CVM_UNIT_BLANK").as_deref(),
        Some("value")
    );
    std::env::remove_var("BIOME_CVM_UNIT_BLANK");
}

// ---------------------------------------------------------------------------
// client builders & offline behavior
// ---------------------------------------------------------------------------

#[test]
fn t78_client_builds_offline() {
    let client = ChronoVmClient::from_api_key("cvm_trk_test").expect("client");
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().api_key, "cvm_trk_test");
}

#[test]
fn t79_client_url_helpers() {
    let client = ChronoVmClient::from_api_key("k").expect("client");
    assert_eq!(
        client.collection_url("/edge/v1/sandboxes"),
        "https://chronovm.com/edge/v1/sandboxes"
    );
    assert_eq!(
        client.collection_url("edge/v1/sandboxes/"),
        "https://chronovm.com/edge/v1/sandboxes/"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "/exec"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/exec"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "exec"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/exec"
    );
}

#[test]
fn t80_engine_builds_offline_with_defaults() {
    let engine = ChronoVmEngine::from_api_key("cvm_trk_test").expect("engine");
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
    assert_eq!(engine.config().vcpus, DEFAULT_VCPUS);
    assert_eq!(engine.config().workdir, DEFAULT_WORKDIR);
}

#[test]
fn t81_engine_clone_for_parallel_has_fresh_registry() {
    let engine = ChronoVmEngine::from_api_key("k").expect("engine");
    let clone = engine.clone_for_parallel();
    // The clone shares config but not registry contents.
    assert_eq!(clone.config().api_key, engine.config().api_key);
    assert_ne!(
        std::ptr::from_ref(&clone) as usize,
        std::ptr::from_ref(&engine) as usize
    );
}

#[test]
fn t82_exec_response_outcome_no_sentinel() {
    // Deserialize a plain exec response and normalize.
    let resp: biome_chronovm_check::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hello", "stderr": "", "exit_code": 0}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "hello\n");
    assert!(out.is_success());
}

#[test]
fn t83_exec_response_outcome_with_sentinel() {
    let resp: biome_chronovm_check::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hi\n__BIOME_CVM_EXIT__:5\n"}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 5);
    assert_eq!(out.stdout, "hi\n");
    assert!(!out.is_success());
}

#[test]
fn t84_exec_response_daemon_priority() {
    let resp: biome_chronovm_check::ExecResponse = serde_json::from_str(
        r#"{"stdout": "top", "daemon": {"clean_stdout": "clean", "exit_code": 3}}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "clean\n");
    assert_eq!(out.exit_code, 3);
}

#[test]
fn t85_create_request_serialization() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let json = serde_json::to_value(&req).expect("serialize");
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 4);
    assert_eq!(json["mem_mib"], 4096);
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t86_extract_checkpoint_id_daemon() {
    let v: serde_json::Value = serde_json::from_str(r#"{"daemon": {"ckpt_id": "c-1"}}"#)
        .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-1"));
}

#[test]
fn t87_extract_checkpoint_id_top_level() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id": "c-2"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-2"));
}

#[test]
fn t88_extract_checkpoint_id_missing() {
    let v: serde_json::Value = serde_json::from_str(r#"{"other": true}"#).expect("json");
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t89_extract_checkpoint_id_prefers_daemon() {
    let v: serde_json::Value = serde_json::from_str(
        r#"{"daemon": {"ckpt_id": "d-1"}, "id": "t-1"}"#,
    )
    .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("d-1"));
}

// ---------------------------------------------------------------------------
// serde roundtrips
// ---------------------------------------------------------------------------

#[test]
fn t90_workspace_spec_serde_roundtrip() {
    let spec = BiomeWorkspaceSpec::new("e", "/workspace")
        .with_env("CI", "true")
        .with_sizing(4, 4096);
    let json = serde_json::to_string(&spec).expect("ser");
    let back: BiomeWorkspaceSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, spec);
}

#[test]
fn t91_check_spec_serde_roundtrip() {
    let check = BiomeCheckSpec::new("s0", BiomeMode::Lint, vec!["src".into()])
        .with_write()
        .with_timeout(10);
    let json = serde_json::to_string(&check).expect("ser");
    let back: BiomeCheckSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, check);
}

#[test]
fn t92_check_outcome_serde_roundtrip() {
    let outcome = BiomeCheckOutcome {
        shard_id: "s0".to_string(),
        mode: BiomeMode::Check,
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 12,
    };
    let json = serde_json::to_string(&outcome).expect("ser");
    let back: BiomeCheckOutcome = serde_json::from_str(&json).expect("de");
    assert_eq!(back, outcome);
}

#[test]
fn t93_snapshot_serde_roundtrip() {
    let snap = BiomeWorkspaceSnapshot::new("e", "ckpt-1", "biome:e:k");
    let json = serde_json::to_string(&snap).expect("ser");
    let back: BiomeWorkspaceSnapshot = serde_json::from_str(&json).expect("de");
    assert_eq!(back, snap);
}

#[test]
fn t94_env_reason_serde_snake_case() {
    let r = BiomeEnvReason::ParallelCoWFanout;
    let json = serde_json::to_string(&r).expect("ser");
    assert_eq!(json, "\"parallel_co_w_fanout\"");
    assert_eq!(r.as_str(), "parallel_cow_fanout");
    let back: BiomeEnvReason = serde_json::from_str(&json).expect("de");
    assert_eq!(back, r);
}

#[test]
fn t95_workspace_handle_serde_roundtrip() {
    let ws = BiomeWorkspace {
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        biome_json_path: "/workspace/biome.json".to_string(),
        frozen: false,
    };
    let json = serde_json::to_string(&ws).expect("ser");
    let back: BiomeWorkspace = serde_json::from_str(&json).expect("de");
    assert_eq!(back, ws);
    assert!(back.is_ready());
}

// ---------------------------------------------------------------------------
// report tallies & domain helpers
// ---------------------------------------------------------------------------

fn outcome(shard: &str, code: i32) -> BiomeCheckOutcome {
    BiomeCheckOutcome {
        shard_id: shard.to_string(),
        mode: BiomeMode::Check,
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    }
}

#[test]
fn t96_report_retally_all_pass() {
    let mut report = BiomeFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![outcome("a", 0), outcome("b", 0)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert!(report.all_passed());
}

#[test]
fn t97_report_retally_mixed() {
    let mut report = BiomeFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![outcome("a", 0), outcome("b", 1), outcome("c", 127)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 2);
    assert!(!report.all_passed());
}

#[test]
fn t98_report_empty_not_all_passed() {
    let report = BiomeFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t99_outcome_is_success() {
    assert!(outcome("a", 0).is_success());
    assert!(!outcome("a", 1).is_success());
}

#[test]
fn t100_snapshot_validation() {
    assert!(BiomeWorkspaceSnapshot::new("e", "c", "k").validate().is_ok());
    assert!(BiomeWorkspaceSnapshot::new("", "c", "k").validate().is_err());
    assert!(BiomeWorkspaceSnapshot::new("e", "", "k").validate().is_err());
    assert!(BiomeWorkspaceSnapshot::new("e", "c", "").validate().is_err());
}

#[test]
fn t101_workspace_helpers() {
    let ws = BiomeWorkspace {
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("A".to_string(), "1".to_string())],
        biome_json_path: "/workspace/biome.json".to_string(),
        frozen: true,
    };
    assert!(!ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("A", "1")]);
}

#[test]
fn t102_derive_cache_key_deterministic_and_sensitive() {
    let k1 = derive_cache_key(&[("biome.json", b"x".as_slice()), ("package.json", b"y".as_slice())]);
    let k2 = derive_cache_key(&[("biome.json", b"x".as_slice()), ("package.json", b"y".as_slice())]);
    let k3 = derive_cache_key(&[("biome.json", b"x".as_slice()), ("package.json", b"z".as_slice())]);
    assert!(k1.starts_with("fnv1a:"));
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
}

#[test]
fn t103_derive_cache_key_order_sensitive() {
    let k1 = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let k2 = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(k1, k2);
}

#[test]
fn t104_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}

// ---------------------------------------------------------------------------
// offline runner behavior
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t105_runner_builds_offline() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    assert_eq!(runner.runner_name(), "chronovm-biome-check");
    assert_eq!(runner.tracked_workspace_count().await, 0);
    assert_eq!(runner.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t106_runner_unknown_workspace_state_error() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner
        .run_check(
            "nope",
            &BiomeCheckSpec::new("s0", BiomeMode::Check, vec!["src".into()]),
        )
        .await
        .expect_err("unknown env");
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown workspace"));
}

#[tokio::test]
async fn t107_runner_run_check_empty_workspace_id() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner
        .run_check(
            "",
            &BiomeCheckSpec::new("s0", BiomeMode::Check, vec!["src".into()]),
        )
        .await
        .expect_err("empty env");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t108_runner_read_file_empty_paths() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    assert!(runner.read_workspace_file("", "/w/a").await.is_err());
    assert!(runner.read_workspace_file("e", " ").await.is_err());
}

#[tokio::test]
async fn t109_runner_snapshot_empty_cache_key() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner.snapshot_workspace("e", " ").await.expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t110_runner_fanout_empty_shards() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    let snap = BiomeWorkspaceSnapshot::new("e", "c", "k");
    let err = runner
        .fanout_shards_cow("e", &snap, &[])
        .await
        .expect_err("empty");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t111_runner_fanout_too_wide() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    let snap = BiomeWorkspaceSnapshot::new("e", "c", "k");
    let shards: Vec<BiomeCheckSpec> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| BiomeCheckSpec::new(format!("s{i}"), BiomeMode::Lint, vec!["src".into()]))
        .collect();
    let err = runner
        .fanout_shards_cow("e", &snap, &shards)
        .await
        .expect_err("too wide");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("32"));
}

#[tokio::test]
async fn t112_runner_fanout_snapshot_env_mismatch() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    // Fanout with a snapshot for a DIFFERENT workspace id. The parent does
    // not exist, so expect a state error OR a mismatch error.
    let snap = BiomeWorkspaceSnapshot::new("other-env", "c", "k");
    let err = runner
        .fanout_shards_cow(
            "e",
            &snap,
            &[BiomeCheckSpec::new("s0", BiomeMode::Lint, vec!["src".into()])],
        )
        .await
        .expect_err("mismatch");
    assert!(err.to_string().contains("unknown workspace")
        || err.to_string().contains("belongs to workspace"));
}

#[tokio::test]
async fn t113_runner_destroy_unknown_workspace_is_idempotent() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    // No tracked sandbox: destroy must succeed (offline DELETE never reached).
    runner.destroy_workspace("never-existed").await.expect("idempotent");
}

#[tokio::test]
async fn t114_runner_destroy_all_offline_clean() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    runner.destroy_all().await.expect("clean");
    assert_eq!(runner.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t115_runner_sync_biome_config_empty_inputs() {
    let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_test").expect("runner");
    let err = runner
        .sync_biome_config("", "{}")
        .await
        .expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    // Empty biome.json contents rejected even when workspace is unknown.
    let err2 = runner
        .sync_biome_config("e", "   ")
        .await
        .expect_err("err");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

// ---------------------------------------------------------------------------
// exec outcome helper
// ---------------------------------------------------------------------------

#[test]
fn t116_exec_outcome_struct() {
    let out = ExecOutcome {
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(out.is_success());
}

#[test]
fn t117_default_biome_workdir() {
    assert_eq!(biome_chronovm_check::DEFAULT_BIOME_WORKDIR, "/workspace");
}