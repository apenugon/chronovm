//! Comprehensive unit tests for the Foundry ChronoVM runner crate.

use foundry_chronovm_runner::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_forge_command,
    build_mkdir_script, build_read_file_script, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, ChronoVmEngine, ChronoVmFoundryRunner, CreateSandboxRequest, Error, ErrorKind,
    ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL,
    DEFAULT_FOUNDRY_WORKDIR, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, ForgeAction, ForgeArtifactKind, ForgeFanoutReport, ForgeJobOutcome,
    ForgeJobSpec, FoundryEnvReason, FoundryKvmRunner, FoundryWorkspace, FoundryWorkspaceSnapshot,
    FoundryWorkspaceSpec, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__FOUNDRY_CVM_EXIT__:");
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
    assert_eq!(BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(WORKDIR_ENV, "CHRONOVM_WORKDIR");
}

#[test]
fn t07_default_foundry_workdir() {
    assert_eq!(DEFAULT_FOUNDRY_WORKDIR, "/workspace");
}

// ---------------------------------------------------------------------------
// shell quoting
// ---------------------------------------------------------------------------

#[test]
fn t10_shell_quote_simple() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn t11_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn t12_shell_quote_spaces() {
    assert_eq!(shell_quote("a b c"), "'a b c'");
}

#[test]
fn t13_shell_quote_single_quote() {
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
}

#[test]
fn t14_shell_quote_dollar() {
    assert_eq!(shell_quote("$HOME"), "'$HOME'");
}

#[test]
fn t15_shell_quote_semicolons() {
    assert_eq!(shell_quote("a;rm -rf /"), "'a;rm -rf /'");
}

#[test]
fn t16_shell_quote_newline() {
    assert_eq!(shell_quote("a\nb"), "'a\nb'");
}

#[test]
fn t17_shell_quote_backtick() {
    assert_eq!(shell_quote("`id`"), "'`id`'");
}

// ---------------------------------------------------------------------------
// env / cwd / timeout command composition
// ---------------------------------------------------------------------------

#[test]
fn t20_build_env_export_quotes_values() {
    assert_eq!(
        build_env_export("ETH_RPC_URL", "http://x"),
        "export 'ETH_RPC_URL'='http://x'"
    );
}

#[test]
fn t21_build_env_export_with_space() {
    assert_eq!(
        build_env_export("SOLC_FLAGS", "-O3 --via-ir"),
        "export 'SOLC_FLAGS'='-O3 --via-ir'"
    );
}

#[test]
fn t22_env_and_cwd_with_cwd() {
    let cmd = build_env_and_cwd_command("forge build", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && forge build");
}

#[test]
fn t23_env_and_cwd_without_cwd() {
    let cmd = build_env_and_cwd_command("forge build", None, &[]);
    assert_eq!(cmd, "forge build");
}

#[test]
fn t24_env_and_cwd_blank_cwd_ignored() {
    let cmd = build_env_and_cwd_command("forge build", Some("   "), &[]);
    assert_eq!(cmd, "forge build");
}

#[test]
fn t25_env_and_cwd_with_env_vars() {
    let cmd = build_env_and_cwd_command(
        "forge test",
        Some("/workspace"),
        &[("CI", "true"), ("FOUNDRY_PROFILE", "ci")],
    );
    assert_eq!(
        cmd,
        "cd '/workspace' && export 'CI'='true' && export 'FOUNDRY_PROFILE'='ci' && forge test"
    );
}

#[test]
fn t26_command_with_timeout() {
    let cmd = build_command_with_timeout("forge build", None, Some(60));
    assert_eq!(cmd, "timeout 60 sh -c 'forge build'");
}

#[test]
fn t27_command_with_timeout_and_cwd() {
    let cmd = build_command_with_timeout("forge build", Some("/workspace"), Some(5));
    assert_eq!(cmd, r#"timeout 5 sh -c 'cd '\''/workspace'\'' && forge build'"#);
}

#[test]
fn t28_command_without_timeout() {
    let cmd = build_command_with_timeout("forge build", None, None);
    assert_eq!(cmd, "forge build");
}

#[test]
fn t29_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("forge build", None, Some(0));
    assert_eq!(cmd, "forge build");
}

#[test]
fn t30_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("__rc=$?"));
    assert!(wrapped.contains("echo hi"));
}

#[test]
fn t31_mkdir_script() {
    assert_eq!(build_mkdir_script("/workspace"), "mkdir -p '/workspace'");
}

#[test]
fn t32_read_file_script() {
    assert_eq!(
        build_read_file_script("/workspace/out/a.json"),
        "base64 '/workspace/out/a.json'"
    );
}

#[test]
fn t33_write_file_script() {
    let script = build_write_file_script("/workspace/foundry.toml", "QUJD");
    assert!(script.contains("base64 -d"));
    assert!(script.contains("QUJD"));
    assert!(script.contains("'/workspace/foundry.toml'"));
    assert!(script.contains("mkdir -p"));
}

// ---------------------------------------------------------------------------
// exit-code sentinel extraction
// ---------------------------------------------------------------------------

#[test]
fn t40_extract_exit_code_success() {
    let (clean, code) = extract_exit_code("output line\n__FOUNDRY_CVM_EXIT__:0\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
}

#[test]
fn t41_extract_exit_code_failure() {
    let (_, code) = extract_exit_code("__FOUNDRY_CVM_EXIT__:101\n");
    assert_eq!(code, 101);
}

#[test]
fn t42_extract_exit_code_missing_sentinel() {
    let (clean, code) = extract_exit_code("no sentinel here\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "no sentinel here\n");
}

#[test]
fn t43_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "");
}

#[test]
fn t44_extract_exit_code_cmd_done_fallback() {
    let (_, code) = extract_exit_code("__CMD_DONE__:7\n");
    assert_eq!(code, 7);
}

#[test]
fn t45_extract_exit_code_primary_sentinel_wins() {
    let (_, code) = extract_exit_code("__FOUNDRY_CVM_EXIT__:3\n__CMD_DONE__:9\n");
    assert_eq!(code, 3);
}

#[test]
fn t46_extract_exit_code_garbage_sentinel_ignored() {
    let (_, code) = extract_exit_code("__FOUNDRY_CVM_EXIT__:abc\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
}

#[test]
fn t47_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(101));
}

// ---------------------------------------------------------------------------
// base64 helpers
// ---------------------------------------------------------------------------

#[test]
fn t50_encode_base64_roundtrip() {
    let bytes = b"foundry";
    let enc = encode_base64(bytes);
    assert_eq!(enc, "Zm91bmRyeQ==");
    assert_eq!(decode_base64_lenient(&enc).as_deref(), Some(&b"foundry"[..]));
}

#[test]
fn t51_decode_base64_strips_whitespace() {
    let dec = decode_base64_lenient("Zm91\nbmRyeQ==\r\n");
    assert_eq!(dec.as_deref(), Some(&b"foundry"[..]));
}

#[test]
fn t52_decode_base64_empty() {
    let dec = decode_base64_lenient("   ");
    assert_eq!(dec.as_deref(), Some(&[][..]));
}

#[test]
fn t53_decode_base64_invalid() {
    assert!(decode_base64_lenient("!!!!not base64!!!!").is_none());
}

#[test]
fn t54_encode_base64_empty_bytes() {
    assert_eq!(encode_base64(&[]), "");
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t60_extract_checkpoint_id_daemon_nested() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "ckpt-1"}});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-1"));
}

#[test]
fn t61_extract_checkpoint_id_toplevel() {
    let v = serde_json::json!({"checkpoint_id": "ckpt-2"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-2"));
}

#[test]
fn t62_extract_checkpoint_id_generic_id() {
    let v = serde_json::json!({"id": "ckpt-3"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-3"));
}

#[test]
fn t63_extract_checkpoint_id_missing() {
    let v = serde_json::json!({"nope": true});
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t64_extract_checkpoint_id_skips_blank() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "", "checkpoint_id": "ckpt-4"}});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-4"));
}

// ---------------------------------------------------------------------------
// status mapping
// ---------------------------------------------------------------------------

#[test]
fn t70_status_401_denied() {
    let e = map_status_error(reqwest::StatusCode::from_u16(401).unwrap_or_else(|_| unreachable!()), "no", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn t71_status_404_unavailable() {
    let e = map_status_error(reqwest::StatusCode::from_u16(404).unwrap_or_else(|_| unreachable!()), "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t72_status_409_invalid() {
    let e = map_status_error(reqwest::StatusCode::from_u16(409).unwrap_or_else(|_| unreachable!()), "conflict", "exec");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn t73_status_429_unavailable() {
    let e = map_status_error(reqwest::StatusCode::from_u16(429).unwrap_or_else(|_| unreachable!()), "slow", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t74_status_500_http() {
    let e = map_status_error(reqwest::StatusCode::from_u16(500).unwrap_or_else(|_| unreachable!()), "boom", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// forge action enum
// ---------------------------------------------------------------------------

#[test]
fn t80_forge_action_build() {
    assert_eq!(ForgeAction::Build.as_str(), "build");
}

#[test]
fn t81_forge_action_test() {
    assert_eq!(ForgeAction::Test.as_str(), "test");
}

#[test]
fn t82_forge_action_coverage() {
    assert_eq!(ForgeAction::Coverage.as_str(), "coverage");
}

#[test]
fn t83_forge_action_snapshot() {
    assert_eq!(ForgeAction::Snapshot.as_str(), "snapshot");
}

#[test]
fn t84_forge_action_serde_roundtrip() {
    let json = serde_json::to_string(&ForgeAction::Snapshot).unwrap_or_else(|_| unreachable!());
    assert_eq!(json, "\"snapshot\"");
    let back: ForgeAction =
        serde_json::from_str("\"coverage\"").unwrap_or_else(|_| unreachable!());
    assert_eq!(back, ForgeAction::Coverage);
}

#[test]
fn t85_forge_action_runs_tests() {
    assert!(ForgeAction::Test.runs_tests());
    assert!(!ForgeAction::Build.runs_tests());
    assert!(!ForgeAction::Coverage.runs_tests());
    assert!(!ForgeAction::Snapshot.runs_tests());
}

// ---------------------------------------------------------------------------
// env reason enum
// ---------------------------------------------------------------------------

#[test]
fn t90_env_reason_as_str() {
    assert_eq!(FoundryEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(FoundryEnvReason::UntrustedAudits.as_str(), "untrusted_audits");
    assert_eq!(
        FoundryEnvReason::SolcToolchainRequired.as_str(),
        "solc_toolchain_required"
    );
    assert_eq!(FoundryEnvReason::FfiCheatcodeIsolation.as_str(), "ffi_cheatcode_isolation");
    assert_eq!(FoundryEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
}

#[test]
fn t91_env_reason_serde_roundtrip() {
    let json = serde_json::to_string(&FoundryEnvReason::UntrustedAudits).unwrap_or_else(|_| unreachable!());
    assert_eq!(json, "\"untrusted_audits\"");
}

// ---------------------------------------------------------------------------
// artifact kind enum
// ---------------------------------------------------------------------------

#[test]
fn t100_artifact_kind_maps_to_action() {
    assert_eq!(ForgeArtifactKind::CompiledArtifacts.action(), ForgeAction::Build);
    assert_eq!(ForgeArtifactKind::BuildCache.action(), ForgeAction::Build);
    assert_eq!(ForgeArtifactKind::CoverageLcov.action(), ForgeAction::Coverage);
    assert_eq!(ForgeArtifactKind::GasSnapshot.action(), ForgeAction::Snapshot);
    assert_eq!(ForgeArtifactKind::TestReportJson.action(), ForgeAction::Test);
}

#[test]
fn t101_artifact_kind_as_str() {
    assert_eq!(ForgeArtifactKind::CompiledArtifacts.as_str(), "compiled_artifacts");
    assert_eq!(ForgeArtifactKind::GasSnapshot.as_str(), "gas_snapshot");
}

#[test]
fn t102_artifact_kind_path() {
    assert_eq!(
        ForgeArtifactKind::CompiledArtifacts.artifact_path("/workspace"),
        "/workspace/out"
    );
    assert_eq!(
        ForgeArtifactKind::BuildCache.artifact_path("/workspace"),
        "/workspace/cache"
    );
    assert_eq!(
        ForgeArtifactKind::GasSnapshot.artifact_path("/workspace"),
        "/workspace/.gas-snapshot"
    );
}

#[test]
fn t103_artifact_kind_path_strips_trailing_slash() {
    let p = ForgeArtifactKind::CompiledArtifacts.artifact_path("/workspace/");
    assert!(!p.contains("//"));
    assert!(p.ends_with("/out"));
}

// ---------------------------------------------------------------------------
// workspace spec
// ---------------------------------------------------------------------------

#[test]
fn t110_workspace_spec_defaults() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
    assert!(spec.validate().is_ok());
}

#[test]
fn t111_workspace_spec_rejects_blank_id() {
    let spec = FoundryWorkspaceSpec::new("  ", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t112_workspace_spec_rejects_relative_workdir() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "workspace");
    let e = spec.validate().err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[test]
fn t113_workspace_spec_rejects_blank_template() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace").with_template("   ");
    assert!(spec.validate().is_err());
}

#[test]
fn t114_workspace_spec_rejects_zero_vcpus() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace").with_sizing(0, 2048);
    assert!(spec.validate().is_err());
}

#[test]
fn t115_workspace_spec_sanitize_zero_mem() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace").with_sizing(2, 0);
    assert_eq!(spec.mem_mib, 1);
    assert!(spec.validate().is_ok());
}

#[test]
fn t116_workspace_spec_rejects_blank_env_key() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace").with_env(" ", "1");
    assert!(spec.validate().is_err());
}

#[test]
fn t117_workspace_spec_with_env_appends() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace")
        .with_env("A", "1")
        .with_env("B", "2");
    assert_eq!(spec.env_vars.len(), 2);
}

#[test]
fn t118_workspace_spec_foundry_toml_path() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace");
    assert_eq!(spec.foundry_toml_path(), "/workspace/foundry.toml");
}

#[test]
fn t119_workspace_spec_foundry_toml_path_no_double_slash() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace/app");
    assert_eq!(spec.foundry_toml_path(), "/workspace/app/foundry.toml");
}

#[test]
fn t119b_workspace_spec_remappings_path() {
    let spec = FoundryWorkspaceSpec::new("ws-1", "/workspace/app");
    assert_eq!(spec.remappings_path(), "/workspace/app/remappings.txt");
}

// ---------------------------------------------------------------------------
// job spec + command rendering
// ---------------------------------------------------------------------------

#[test]
fn t120_job_spec_defaults() {
    let job = ForgeJobSpec::new("j0", "forge");
    assert_eq!(job.action, ForgeAction::Build);
    assert!(job.match_contract.is_none());
    assert!(job.match_test.is_none());
    assert!(job.fuzz_runs.is_none());
    assert!(job.fuzz_seed.is_none());
    assert!(!job.ffi);
    assert!(!job.json_output);
    assert!(job.profile.is_none());
    assert!(job.cwd.is_none());
    assert!(job.env.is_empty());
    assert!(job.timeout_secs.is_none());
    assert!(job.validate().is_ok());
}

#[test]
fn t121_job_spec_rejects_blank_job_id() {
    let job = ForgeJobSpec::new(" ", "forge");
    assert!(job.validate().is_err());
}

#[test]
fn t122_job_spec_rejects_blank_runner() {
    let job = ForgeJobSpec::new("j0", "   ");
    assert!(job.validate().is_err());
}

#[test]
fn t123_job_spec_rejects_blank_match_contract() {
    let job = ForgeJobSpec::new("j0", "forge").with_match_contract("  ");
    assert!(job.validate().is_err());
}

#[test]
fn t124_job_spec_rejects_blank_match_test() {
    let job = ForgeJobSpec::new("j0", "forge").with_match_test("");
    assert!(job.validate().is_err());
}

#[test]
fn t125_job_spec_rejects_zero_fuzz_runs() {
    let job = ForgeJobSpec::new("j0", "forge").with_fuzz_runs(0);
    assert!(job.validate().is_err());
}

#[test]
fn t125b_job_spec_rejects_blank_fuzz_seed() {
    let job = ForgeJobSpec::new("j0", "forge").with_fuzz_seed("  ");
    assert!(job.validate().is_err());
}

#[test]
fn t125c_job_spec_rejects_blank_profile() {
    let job = ForgeJobSpec::new("j0", "forge").with_profile(" ");
    assert!(job.validate().is_err());
}

#[test]
fn t126_job_spec_rejects_blank_env_key() {
    let job = ForgeJobSpec::new("j0", "forge").with_env("", "1");
    assert!(job.validate().is_err());
}

#[test]
fn t127_job_spec_rejects_zero_timeout() {
    let job = ForgeJobSpec::new("j0", "forge").with_timeout(0);
    assert!(job.validate().is_err());
}

#[test]
fn t128_forge_command_minimal_build() {
    let job = ForgeJobSpec::new("j0", "forge");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(cmd, "'forge' build --no-ffi");
}

#[test]
fn t129_forge_command_action_test() {
    let job = ForgeJobSpec::new("j0", "forge").with_action(ForgeAction::Test);
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("'forge' test"));
}

#[test]
fn t130_forge_command_ffi_flag_true() {
    let job = ForgeJobSpec::new("j0", "forge").with_action(ForgeAction::Test).with_ffi(true);
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--ffi"));
    assert!(!cmd.contains("--no-ffi"));
}

#[test]
fn t131_forge_command_ffi_flag_false() {
    let job = ForgeJobSpec::new("j0", "forge").with_ffi(false);
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--no-ffi"));
}

#[test]
fn t132_forge_command_match_contract_quoted() {
    let job = ForgeJobSpec::new("j0", "forge")
        .with_action(ForgeAction::Test)
        .with_match_contract("Token Test");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--match-contract 'Token Test'"));
}

#[test]
fn t133_forge_command_match_test() {
    let job = ForgeJobSpec::new("j0", "forge")
        .with_action(ForgeAction::Test)
        .with_match_test("testMint");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--match-test 'testMint'"));
}

#[test]
fn t134_forge_command_fuzz_runs() {
    let job = ForgeJobSpec::new("j0", "forge")
        .with_action(ForgeAction::Test)
        .with_fuzz_runs(1024);
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--fuzz-runs 1024"));
}

#[test]
fn t135_forge_command_fuzz_seed_quoted() {
    let job = ForgeJobSpec::new("j0", "forge")
        .with_action(ForgeAction::Test)
        .with_fuzz_seed("abc123");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--fuzz-seed 'abc123'"));
}

#[test]
fn t136_forge_command_blank_fuzz_seed_ignored() {
    let job = ForgeJobSpec::new("j0", "forge").with_fuzz_seed("   ");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--fuzz-seed"));
}

#[test]
fn t137_forge_command_json_flag() {
    let job = ForgeJobSpec::new("j0", "forge").with_json_output(true);
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--json"));
}

#[test]
fn t138_forge_command_no_json_by_default() {
    let cmd = build_forge_command(&ForgeJobSpec::new("j0", "forge")).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--json"));
}

#[test]
fn t139_forge_command_profile() {
    let job = ForgeJobSpec::new("j0", "forge").with_profile("ci");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--profile 'ci'"));
}

#[test]
fn t140_forge_command_blank_profile_ignored() {
    let job = ForgeJobSpec::new("j0", "forge").with_profile("  ");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--profile"));
}

#[test]
fn t141_forge_command_blank_match_contract_ignored() {
    let job = ForgeJobSpec::new("j0", "forge").with_match_contract("   ");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--match-contract"));
}

#[test]
fn t142_forge_command_rejects_blank_runner() {
    let job = ForgeJobSpec::new("j0", "   ");
    let e = build_forge_command(&job).err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[test]
fn t143_forge_command_rendered_command_delegates() {
    let job = ForgeJobSpec::new("j0", "forge").with_action(ForgeAction::Coverage);
    let a = job.rendered_command().unwrap_or_else(|_| unreachable!());
    let b = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(a, b);
}

#[test]
fn t144_forge_command_custom_runner_quoted() {
    let job = ForgeJobSpec::new("j0", "/usr/local/bin/forge").with_action(ForgeAction::Snapshot);
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.starts_with("'/usr/local/bin/forge' snapshot"));
}

#[test]
fn t145_forge_command_full_matrix() {
    let job = ForgeJobSpec::new("j0", "forge")
        .with_action(ForgeAction::Test)
        .with_ffi(true)
        .with_match_contract("TokenTest")
        .with_match_test("testFuzz")
        .with_fuzz_runs(256)
        .with_fuzz_seed("seed-1")
        .with_json_output(true)
        .with_profile("ci");
    let cmd = build_forge_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--ffi"));
    assert!(cmd.contains("--match-contract 'TokenTest'"));
    assert!(cmd.contains("--match-test 'testFuzz'"));
    assert!(cmd.contains("--fuzz-runs 256"));
    assert!(cmd.contains("--fuzz-seed 'seed-1'"));
    assert!(cmd.contains("--json"));
    assert!(cmd.contains("--profile 'ci'"));
}

// ---------------------------------------------------------------------------
// outcome + report
// ---------------------------------------------------------------------------

fn sample_outcome(job: &str, code: i32) -> ForgeJobOutcome {
    ForgeJobOutcome {
        job_id: job.to_string(),
        action: ForgeAction::Test,
        workspace_id: "ws-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 5,
    }
}

#[test]
fn t150_outcome_is_success() {
    assert!(sample_outcome("a", 0).is_success());
    assert!(!sample_outcome("a", 101).is_success());
}

#[test]
fn t151_report_retally_mixed() {
    let mut report = ForgeFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome("a", 0), sample_outcome("b", 1), sample_outcome("c", 0)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 1);
}

#[test]
fn t152_report_all_passed_true() {
    let report = ForgeFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome("a", 0)],
        passed: 1,
        failed: 0,
    };
    assert!(report.all_passed());
}

#[test]
fn t153_report_all_passed_false_when_empty() {
    let report = ForgeFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t154_report_all_passed_false_with_failure() {
    let mut report = ForgeFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome("a", 1)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert!(!report.all_passed());
}

// ---------------------------------------------------------------------------
// workspace + snapshot types
// ---------------------------------------------------------------------------

fn sample_workspace() -> FoundryWorkspace {
    FoundryWorkspace {
        workspace_id: "ws-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("CI".to_string(), "true".to_string())],
        foundry_toml_path: "/workspace/foundry.toml".to_string(),
        frozen: false,
    }
}

#[test]
fn t160_workspace_is_ready_when_not_frozen() {
    assert!(sample_workspace().is_ready());
}

#[test]
fn t161_workspace_not_ready_when_frozen() {
    let mut ws = sample_workspace();
    ws.frozen = true;
    assert!(!ws.is_ready());
}

#[test]
fn t162_workspace_env_pairs_borrowed() {
    let ws = sample_workspace();
    let pairs = ws.env_pairs();
    assert_eq!(pairs, vec![("CI", "true")]);
}

#[test]
fn t163_snapshot_new_and_validate() {
    let snap = FoundryWorkspaceSnapshot::new("ws-1", "ckpt-1", "foundry:ws-1:key");
    assert!(snap.validate().is_ok());
}

#[test]
fn t164_snapshot_validate_rejects_blank_workspace() {
    let snap = FoundryWorkspaceSnapshot::new(" ", "ckpt-1", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t165_snapshot_validate_rejects_blank_checkpoint() {
    let snap = FoundryWorkspaceSnapshot::new("ws-1", "", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t166_snapshot_validate_rejects_blank_cache_key() {
    let snap = FoundryWorkspaceSnapshot::new("ws-1", "ckpt-1", "  ");
    assert!(snap.validate().is_err());
}

// ---------------------------------------------------------------------------
// config + client + engine constructors
// ---------------------------------------------------------------------------

#[test]
fn t170_config_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com/", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
    let _ = cfg;
}

#[test]
fn t171_config_defaults() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "k");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.workdir, DEFAULT_WORKDIR);
}

#[test]
fn t172_config_builder_overrides() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "k")
        .with_template("other")
        .with_vcpus(8)
        .with_mem_mib(4096)
        .with_workdir("/repo");
    assert_eq!(cfg.template, "other");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/repo");
}

#[test]
fn t173_config_missing_api_key() {
    // Clear env for the duration of this test's lookup path.
    std::env::remove_var(API_KEY_ENV);
    let e = ChronoVmConfig::from_env().err();
    assert!(matches!(e, Some(Error::MissingApiKey)));
}

#[test]
fn t174_client_construction() {
    let client = ChronoVmClient::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().template, DEFAULT_TEMPLATE);
}

#[test]
fn t175_client_url_helpers() {
    let client = ChronoVmClient::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(client.collection_url("edge/v1/sandboxes"), "https://chronovm.com/edge/v1/sandboxes");
    assert_eq!(
        client.sandbox_subpath("sbx-1", "/sleep"),
        "https://chronovm.com/edge/v1/sandboxes/sbx-1/sleep"
    );
    assert_eq!(
        client.sandbox_subpath("sbx-1", "wake"),
        "https://chronovm.com/edge/v1/sandboxes/sbx-1/wake"
    );
}

#[test]
fn t176_engine_construction() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(engine.config().api_key, "k");
    assert_eq!(engine.config().template, "coding-agent");
}

#[tokio::test]
async fn t177_engine_clone_for_parallel_is_empty() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.config().api_key, "k");
    assert_eq!(clone.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn t178_engine_resolve_unknown_passthrough() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
}

#[tokio::test]
async fn t179_engine_register_and_resolve() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    engine.register_sandbox("ws-1", "sbx-9".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("ws-1").await, "sbx-9");
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(engine.tracked_sandbox_names().await, vec!["ws-1".to_string()]);
    let taken = engine.unregister_take_sandbox("ws-1").await;
    assert_eq!(taken.as_deref(), Some("sbx-9"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn t180_engine_destroy_all_empty() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(engine.destroy_all_sandboxes().await.is_ok());
}

#[tokio::test]
async fn t181_engine_destroy_unknown_idempotent() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    // No sandbox registered under this name; destroy must succeed silently.
    assert!(engine.destroy_registered_sandbox("never-existed").await.is_ok());
}

#[tokio::test]
async fn t182_runner_requires_known_workspace() {
    let runner = ChronoVmFoundryRunner::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = runner
        .run_job("nope", &ForgeJobSpec::new("j0", "forge"))
        .await
        .err();
    assert!(matches!(e, Some(Error::State(_))));
}

#[tokio::test]
async fn t183_runner_rejects_blank_workspace_id() {
    let runner = ChronoVmFoundryRunner::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = runner
        .run_job("  ", &ForgeJobSpec::new("j0", "forge"))
        .await
        .err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t184_runner_snapshot_rejects_blank_cache_key() {
    let runner = ChronoVmFoundryRunner::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = runner.snapshot_compiled_workspace("ws-1", " ").await.err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t185_runner_fanout_rejects_empty_jobs() {
    let runner = ChronoVmFoundryRunner::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let snap = FoundryWorkspaceSnapshot::new("ws-1", "ckpt-1", "foundry:ws-1:k");
    let e = runner.fanout_shards_cow("ws-1", &snap, &[]).await.err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t186_runner_destroy_all_on_empty() {
    let runner = ChronoVmFoundryRunner::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(runner.destroy_all().await.is_ok());
    assert_eq!(runner.tracked_workspace_count().await, 0);
    assert_eq!(runner.tracked_snapshot_count().await, 0);
}

#[test]
fn t187_runner_name_and_accessors() {
    let runner = ChronoVmFoundryRunner::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(FoundryKvmRunner::runner_name(&runner), "chronovm-foundry-runner");
    assert_eq!(runner.engine().config().template, "coding-agent");
    let arc = ChronoVmFoundryRunner::arc(ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!()));
    assert_eq!(FoundryKvmRunner::runner_name(&*arc), "chronovm-foundry-runner");
}

#[tokio::test]
async fn t188_get_workspace_missing() {
    let runner = ChronoVmFoundryRunner::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(runner.get_workspace("nope").await.is_none());
}

#[tokio::test]
async fn t189_read_workspace_file_blank_guest_path() {
    let runner = ChronoVmFoundryRunner::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = runner.read_workspace_file("ws-1", "  ").await.err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

// ---------------------------------------------------------------------------
// exec response normalization
// ---------------------------------------------------------------------------

fn exec_response(json: &str) -> ExecResponse {
    serde_json::from_str(json).unwrap_or_else(|e| panic!("bad json: {e}"))
}

#[test]
fn t200_exec_response_toplevel_stdout() {
    let resp = exec_response(r#"{"stdout":"hi","exit_code":0}"#);
    let out = resp.into_outcome();
    // extract_exit_code normalizes trailing newline on non-empty stdout.
    assert_eq!(out.stdout, "hi\n");
    assert_eq!(out.exit_code, 0);
    assert!(out.is_success());
}

#[test]
fn t201_exec_response_daemon_clean_stdout_wins() {
    let resp = exec_response(
        r#"{"stdout":"top","daemon":{"clean_stdout":"clean","stdout":"dirty","stderr":"e","exit_code":0}}"#,
    );
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "clean\n");
    assert_eq!(out.stderr, "e");
}

#[test]
fn t202_exec_response_daemon_stdout_fallback() {
    let resp = exec_response(r#"{"daemon":{"stdout":"dirty"}}"#);
    assert_eq!(resp.into_outcome().stdout, "dirty\n");
}

#[test]
fn t203_exec_response_sentinel_drives_exit_code() {
    let resp = exec_response(r#"{"stdout":"ok\n__FOUNDRY_CVM_EXIT__:42","exit_code":0}"#);
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 42);
}

#[test]
fn t204_exec_response_missing_fields_default() {
    let resp = exec_response("{}");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, UNKNOWN_EXIT_CODE);
    assert!(out.stdout.is_empty());
    assert!(out.stderr.is_empty());
}

#[test]
fn t205_create_request_serde_shape() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_value(&req).unwrap_or_else(|_| unreachable!());
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 2);
    assert_eq!(json["mem_mib"], 2048);
}

// ---------------------------------------------------------------------------
// error taxonomy
// ---------------------------------------------------------------------------

#[test]
fn t210_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn t211_error_variants_map_to_kinds() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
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
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
}

#[test]
fn t212_error_display_messages() {
    let e = Error::Invalid("bad".into());
    assert!(e.to_string().contains("bad"));
    let e = Error::Process("cmd".into());
    assert!(e.to_string().contains("cmd"));
    let e = Error::Http {
        operation: "exec",
        message: "boom".into(),
    };
    assert!(e.to_string().contains("exec"));
    assert!(e.to_string().contains("boom"));
}

#[test]
fn t213_missing_api_key_error_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("agent/trial"));
}

#[test]
fn t214_from_serde_json_error() {
    let e: Error = serde_json::from_str::<u8>("not a number").err().map_or(Error::MissingApiKey, Error::from);
    assert!(matches!(e, Error::Decode { .. }));
}

// ---------------------------------------------------------------------------
// derive_cache_key
// ---------------------------------------------------------------------------

#[test]
fn t220_derive_cache_key_deterministic() {
    let a = derive_cache_key(&[("foundry.toml", b"app".as_slice())]);
    let b = derive_cache_key(&[("foundry.toml", b"app".as_slice())]);
    assert_eq!(a, b);
    assert!(a.starts_with("fnv1a:"));
}

#[test]
fn t221_derive_cache_key_order_sensitive() {
    let a = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let b = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(a, b);
}

#[test]
fn t222_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}