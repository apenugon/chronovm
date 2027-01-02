//! Comprehensive unit tests for the Dioxus ChronoVM builder crate.

use dioxus_chronovm_builder::{
    build_command_with_timeout, build_dioxus_command, build_env_and_cwd_command,
    build_env_export, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, derive_cache_key, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, ChronoVmEngine, ChronoVmDioxusBuilder, CreateSandboxRequest,
    Error, ErrorKind, ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_DIOXUS_WORKDIR, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKDIR, DioxusArtifactKind, DioxusBuildOutcome, DioxusBuildSpec, DioxusEnvReason,
    DioxusKvmBuilder, DioxusMatrixReport, DioxusPlatform, DioxusWorkspace, DioxusWorkspaceSnapshot,
    DioxusWorkspaceSpec, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__DIOXUS_CVM_EXIT__:");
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
fn t07_default_dioxus_workdir() {
    assert_eq!(DEFAULT_DIOXUS_WORKDIR, "/workspace");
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
        build_env_export("RUST_BACKTRACE", "0"),
        "export 'RUST_BACKTRACE'='0'"
    );
}

#[test]
fn t21_build_env_export_with_space() {
    assert_eq!(
        build_env_export("CFLAGS", "-g -O2"),
        "export 'CFLAGS'='-g -O2'"
    );
}

#[test]
fn t22_env_and_cwd_with_cwd() {
    let cmd = build_env_and_cwd_command("dx build", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && dx build");
}

#[test]
fn t23_env_and_cwd_without_cwd() {
    let cmd = build_env_and_cwd_command("dx build", None, &[]);
    assert_eq!(cmd, "dx build");
}

#[test]
fn t24_env_and_cwd_blank_cwd_ignored() {
    let cmd = build_env_and_cwd_command("dx build", Some("   "), &[]);
    assert_eq!(cmd, "dx build");
}

#[test]
fn t25_env_and_cwd_with_env_vars() {
    let cmd = build_env_and_cwd_command(
        "dx build",
        Some("/workspace"),
        &[("CI", "true"), ("RUST_BACKTRACE", "0")],
    );
    assert_eq!(
        cmd,
        "cd '/workspace' && export 'CI'='true' && export 'RUST_BACKTRACE'='0' && dx build"
    );
}

#[test]
fn t26_command_with_timeout() {
    let cmd = build_command_with_timeout("dx build", None, Some(60));
    assert_eq!(cmd, "timeout 60 sh -c 'dx build'");
}

#[test]
fn t27_command_with_timeout_and_cwd() {
    let cmd = build_command_with_timeout("dx build", Some("/workspace"), Some(5));
    assert_eq!(
        cmd,
        r#"timeout 5 sh -c 'cd '\''/workspace'\'' && dx build'"#
    );
}

#[test]
fn t28_command_without_timeout() {
    let cmd = build_command_with_timeout("dx build", None, None);
    assert_eq!(cmd, "dx build");
}

#[test]
fn t29_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("dx build", None, Some(0));
    assert_eq!(cmd, "dx build");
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
    assert_eq!(build_read_file_script("/workspace/a.txt"), "base64 '/workspace/a.txt'");
}

#[test]
fn t33_write_file_script() {
    let script = build_write_file_script("/workspace/a.txt", "QUJD");
    assert!(script.contains("base64 -d"));
    assert!(script.contains("QUJD"));
    assert!(script.contains("'/workspace/a.txt'"));
    assert!(script.contains("mkdir -p"));
}

// ---------------------------------------------------------------------------
// exit-code sentinel extraction
// ---------------------------------------------------------------------------

#[test]
fn t40_extract_exit_code_success() {
    let (clean, code) = extract_exit_code("output line\n__DIOXUS_CVM_EXIT__:0\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
}

#[test]
fn t41_extract_exit_code_failure() {
    let (_, code) = extract_exit_code("__DIOXUS_CVM_EXIT__:101\n");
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
    let (_, code) = extract_exit_code("__DIOXUS_CVM_EXIT__:3\n__CMD_DONE__:9\n");
    assert_eq!(code, 3);
}

#[test]
fn t46_extract_exit_code_garbage_sentinel_ignored() {
    let (_, code) = extract_exit_code("__DIOXUS_CVM_EXIT__:abc\n");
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
    let bytes = b"dioxus";
    let enc = encode_base64(bytes);
    assert_eq!(enc, "ZGlveHVz");
    assert_eq!(decode_base64_lenient(&enc).as_deref(), Some(&b"dioxus"[..]));
}

#[test]
fn t51_decode_base64_strips_whitespace() {
    let dec = decode_base64_lenient("ZGl\n veHVz\r\n");
    assert_eq!(dec.as_deref(), Some(&b"dioxus"[..]));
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
// platform enum
// ---------------------------------------------------------------------------

#[test]
fn t80_platform_web() {
    assert_eq!(DioxusPlatform::Web.as_str(), "web");
}

#[test]
fn t81_platform_desktop() {
    assert_eq!(DioxusPlatform::Desktop.as_str(), "desktop");
}

#[test]
fn t82_platform_fullstack() {
    assert_eq!(DioxusPlatform::Fullstack.as_str(), "fullstack");
}

#[test]
fn t83_platform_server() {
    assert_eq!(DioxusPlatform::Server.as_str(), "server");
}

#[test]
fn t84_platform_static_generation() {
    assert_eq!(DioxusPlatform::StaticGeneration.as_str(), "static-generation");
}

#[test]
fn t85_platform_serde_roundtrip() {
    let json = serde_json::to_string(&DioxusPlatform::Fullstack).unwrap_or_else(|_| unreachable!());
    assert_eq!(json, "\"fullstack\"");
    let back: DioxusPlatform =
        serde_json::from_str("\"static_generation\"").unwrap_or_else(|_| unreachable!());
    assert_eq!(back, DioxusPlatform::StaticGeneration);
}

// ---------------------------------------------------------------------------
// env reason enum
// ---------------------------------------------------------------------------

#[test]
fn t90_env_reason_as_str() {
    assert_eq!(DioxusEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(DioxusEnvReason::WasmToolchainRequired.as_str(), "wasm_toolchain_required");
    assert_eq!(
        DioxusEnvReason::NativeDesktopRendererRequired.as_str(),
        "native_desktop_renderer_required"
    );
    assert_eq!(DioxusEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
}

#[test]
fn t91_env_reason_serde_roundtrip() {
    let json = serde_json::to_string(&DioxusEnvReason::IdleCostFreeze).unwrap_or_else(|_| unreachable!());
    assert_eq!(json, "\"idle_cost_freeze\"");
}

// ---------------------------------------------------------------------------
// artifact kind enum
// ---------------------------------------------------------------------------

#[test]
fn t100_artifact_kind_maps_to_platform() {
    assert_eq!(DioxusArtifactKind::WebBundle.platform(), DioxusPlatform::Web);
    assert_eq!(
        DioxusArtifactKind::DesktopBundle.platform(),
        DioxusPlatform::Desktop
    );
    assert_eq!(
        DioxusArtifactKind::FullstackBundle.platform(),
        DioxusPlatform::Fullstack
    );
    assert_eq!(
        DioxusArtifactKind::ServerBundle.platform(),
        DioxusPlatform::Server
    );
    assert_eq!(
        DioxusArtifactKind::StaticOutput.platform(),
        DioxusPlatform::StaticGeneration
    );
}

#[test]
fn t101_artifact_kind_as_str() {
    assert_eq!(DioxusArtifactKind::WebBundle.as_str(), "web_bundle");
    assert_eq!(DioxusArtifactKind::StaticOutput.as_str(), "static_output");
}

#[test]
fn t102_artifact_kind_path() {
    let p = DioxusArtifactKind::WebBundle.artifact_path("/workspace");
    assert_eq!(p, "/workspace/target/dioxus/web/release/public");
}

#[test]
fn t103_artifact_kind_path_strips_trailing_slash() {
    let p = DioxusArtifactKind::WebBundle.artifact_path("/workspace/");
    assert!(!p.contains("//"));
    assert!(p.ends_with("/public"));
}

// ---------------------------------------------------------------------------
// workspace spec
// ---------------------------------------------------------------------------

#[test]
fn t110_workspace_spec_defaults() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "/workspace");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
    assert!(spec.validate().is_ok());
}

#[test]
fn t111_workspace_spec_rejects_blank_id() {
    let spec = DioxusWorkspaceSpec::new("  ", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t112_workspace_spec_rejects_relative_workdir() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "workspace");
    let e = spec.validate().err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[test]
fn t113_workspace_spec_rejects_blank_template() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "/workspace").with_template("   ");
    assert!(spec.validate().is_err());
}

#[test]
fn t114_workspace_spec_rejects_zero_vcpus() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "/workspace").with_sizing(0, 2048);
    assert!(spec.validate().is_err());
}

#[test]
fn t115_workspace_spec_sanitize_zero_mem() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "/workspace").with_sizing(2, 0);
    assert_eq!(spec.mem_mib, 1);
    assert!(spec.validate().is_ok());
}

#[test]
fn t116_workspace_spec_rejects_blank_env_key() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "/workspace").with_env(" ", "1");
    assert!(spec.validate().is_err());
}

#[test]
fn t117_workspace_spec_with_env_appends() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "/workspace")
        .with_env("A", "1")
        .with_env("B", "2");
    assert_eq!(spec.env_vars.len(), 2);
}

#[test]
fn t118_workspace_spec_dioxus_toml_path() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "/workspace");
    assert_eq!(spec.dioxus_toml_path(), "/workspace/Dioxus.toml");
}

#[test]
fn t119_workspace_spec_dioxus_toml_path_no_double_slash() {
    let spec = DioxusWorkspaceSpec::new("ws-1", "/workspace/app");
    assert_eq!(spec.dioxus_toml_path(), "/workspace/app/Dioxus.toml");
}

// ---------------------------------------------------------------------------
// build spec + command rendering
// ---------------------------------------------------------------------------

#[test]
fn t120_build_spec_defaults() {
    let build = DioxusBuildSpec::new("b0", "dx");
    assert_eq!(build.platform, DioxusPlatform::Web);
    assert!(!build.release);
    assert!(build.features.is_empty());
    assert!(build.package.is_none());
    assert!(build.out_dir.is_none());
    assert!(build.cwd.is_none());
    assert!(build.env.is_empty());
    assert!(build.timeout_secs.is_none());
    assert!(build.validate().is_ok());
}

#[test]
fn t121_build_spec_rejects_blank_job_id() {
    let build = DioxusBuildSpec::new(" ", "dx");
    assert!(build.validate().is_err());
}

#[test]
fn t122_build_spec_rejects_blank_runner() {
    let build = DioxusBuildSpec::new("b0", "   ");
    assert!(build.validate().is_err());
}

#[test]
fn t123_build_spec_rejects_blank_package() {
    let build = DioxusBuildSpec::new("b0", "dx").with_package("  ");
    assert!(build.validate().is_err());
}

#[test]
fn t124_build_spec_rejects_blank_out_dir() {
    let build = DioxusBuildSpec::new("b0", "dx").with_out_dir("");
    assert!(build.validate().is_err());
}

#[test]
fn t125_build_spec_rejects_blank_feature() {
    let build = DioxusBuildSpec::new("b0", "dx").with_feature("  ");
    assert!(build.validate().is_err());
}

#[test]
fn t126_build_spec_rejects_blank_env_key() {
    let build = DioxusBuildSpec::new("b0", "dx").with_env("", "1");
    assert!(build.validate().is_err());
}

#[test]
fn t127_build_spec_rejects_zero_timeout() {
    let build = DioxusBuildSpec::new("b0", "dx").with_timeout(0);
    assert!(build.validate().is_err());
}

#[test]
fn t128_build_command_minimal() {
    let build = DioxusBuildSpec::new("b0", "dx");
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert_eq!(cmd, "'dx' build --platform 'web'");
}

#[test]
fn t129_build_command_release_flag() {
    let build = DioxusBuildSpec::new("b0", "dx").with_release(true);
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--release"));
}

#[test]
fn t130_build_command_no_release_by_default() {
    let cmd = build_dioxus_command(&DioxusBuildSpec::new("b0", "dx")).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--release"));
}

#[test]
fn t131_build_command_platform_quoted() {
    let build = DioxusBuildSpec::new("b0", "dx").with_platform(DioxusPlatform::StaticGeneration);
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--platform 'static-generation'"));
}

#[test]
fn t132_build_command_features_joined() {
    let build = DioxusBuildSpec::new("b0", "dx")
        .with_feature("router")
        .with_feature("ssr");
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--features 'router,ssr'"));
}

#[test]
fn t133_build_command_package() {
    let build = DioxusBuildSpec::new("b0", "dx").with_package("dioxus-app");
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--package 'dioxus-app'"));
}

#[test]
fn t134_build_command_out_dir() {
    let build = DioxusBuildSpec::new("b0", "dx").with_out_dir("/workspace/dist");
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--out-dir '/workspace/dist'"));
}

#[test]
fn t135_build_command_blank_out_dir_ignored() {
    let build = DioxusBuildSpec::new("b0", "dx").with_out_dir("   ");
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--out-dir"));
}

#[test]
fn t136_build_command_blank_package_ignored() {
    let build = DioxusBuildSpec::new("b0", "dx").with_package("  ");
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--package"));
}

#[test]
fn t137_build_command_rejects_blank_runner() {
    let build = DioxusBuildSpec::new("b0", "   ");
    let e = build_dioxus_command(&build).err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[test]
fn t138_build_command_rendered_command_delegates() {
    let build = DioxusBuildSpec::new("b0", "dx");
    let a = build.rendered_command().unwrap_or_else(|_| unreachable!());
    let b = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert_eq!(a, b);
}

#[test]
fn t139_build_command_custom_runner_quoted() {
    let build = DioxusBuildSpec::new("b0", "/usr/local/bin/dx");
    let cmd = build_dioxus_command(&build).unwrap_or_else(|_| unreachable!());
    assert!(cmd.starts_with("'/usr/local/bin/dx' build"));
}

// ---------------------------------------------------------------------------
// outcome + report
// ---------------------------------------------------------------------------

fn sample_outcome(job: &str, code: i32) -> DioxusBuildOutcome {
    DioxusBuildOutcome {
        job_id: job.to_string(),
        platform: DioxusPlatform::Web,
        workspace_id: "ws-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 5,
    }
}

#[test]
fn t140_outcome_is_success() {
    assert!(sample_outcome("a", 0).is_success());
    assert!(!sample_outcome("a", 101).is_success());
}

#[test]
fn t141_report_retally_mixed() {
    let mut report = DioxusMatrixReport {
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
fn t142_report_all_passed_true() {
    let report = DioxusMatrixReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome("a", 0)],
        passed: 1,
        failed: 0,
    };
    assert!(report.all_passed());
}

#[test]
fn t143_report_all_passed_false_when_empty() {
    let report = DioxusMatrixReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t144_report_all_passed_false_with_failure() {
    let mut report = DioxusMatrixReport {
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

fn sample_workspace() -> DioxusWorkspace {
    DioxusWorkspace {
        workspace_id: "ws-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("CI".to_string(), "true".to_string())],
        dioxus_toml_path: "/workspace/Dioxus.toml".to_string(),
        frozen: false,
    }
}

#[test]
fn t150_workspace_is_ready_when_not_frozen() {
    assert!(sample_workspace().is_ready());
}

#[test]
fn t151_workspace_not_ready_when_frozen() {
    let mut ws = sample_workspace();
    ws.frozen = true;
    assert!(!ws.is_ready());
}

#[test]
fn t152_workspace_env_pairs_borrowed() {
    let ws = sample_workspace();
    let pairs = ws.env_pairs();
    assert_eq!(pairs, vec![("CI", "true")]);
}

#[test]
fn t153_snapshot_new_and_validate() {
    let snap = DioxusWorkspaceSnapshot::new("ws-1", "ckpt-1", "dioxus:ws-1:key");
    assert!(snap.validate().is_ok());
}

#[test]
fn t154_snapshot_validate_rejects_blank_workspace() {
    let snap = DioxusWorkspaceSnapshot::new(" ", "ckpt-1", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t155_snapshot_validate_rejects_blank_checkpoint() {
    let snap = DioxusWorkspaceSnapshot::new("ws-1", "", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t156_snapshot_validate_rejects_blank_cache_key() {
    let snap = DioxusWorkspaceSnapshot::new("ws-1", "ckpt-1", "  ");
    assert!(snap.validate().is_err());
}

// ---------------------------------------------------------------------------
// config + client + engine constructors
// ---------------------------------------------------------------------------

#[test]
fn t160_config_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com/", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
    let _ = cfg;
}

#[test]
fn t161_config_defaults() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "k");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.workdir, DEFAULT_WORKDIR);
}

#[test]
fn t162_config_builder_overrides() {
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
fn t163_config_missing_api_key() {
    // Clear env for the duration of this test's lookup path.
    std::env::remove_var(API_KEY_ENV);
    let e = ChronoVmConfig::from_env().err();
    assert!(matches!(e, Some(Error::MissingApiKey)));
}

#[test]
fn t164_client_construction() {
    let client = ChronoVmClient::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().template, DEFAULT_TEMPLATE);
}

#[test]
fn t165_client_url_helpers() {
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
fn t166_engine_construction() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(engine.config().api_key, "k");
    assert_eq!(engine.config().template, "coding-agent");
}

#[tokio::test]
async fn t167_engine_clone_for_parallel_is_empty() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.config().api_key, "k");
    assert_eq!(clone.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn t168_engine_resolve_unknown_passthrough() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
}

#[tokio::test]
async fn t169_engine_register_and_resolve() {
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
async fn t170_engine_destroy_all_empty() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(engine.destroy_all_sandboxes().await.is_ok());
}

#[tokio::test]
async fn t171_engine_destroy_unknown_idempotent() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    // No sandbox registered under this name; destroy must succeed silently.
    assert!(engine.destroy_registered_sandbox("never-existed").await.is_ok());
}

#[tokio::test]
async fn t172_builder_requires_known_workspace() {
    let builder = ChronoVmDioxusBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = builder
        .run_build("nope", &DioxusBuildSpec::new("b0", "dx"))
        .await
        .err();
    assert!(matches!(e, Some(Error::State(_))));
}

#[tokio::test]
async fn t173_builder_rejects_blank_workspace_id() {
    let builder = ChronoVmDioxusBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = builder
        .run_build("  ", &DioxusBuildSpec::new("b0", "dx"))
        .await
        .err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t174_builder_snapshot_rejects_blank_cache_key() {
    let builder = ChronoVmDioxusBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = builder.snapshot_build_cache("ws-1", " ").await.err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t175_builder_fanout_rejects_empty_builds() {
    let builder = ChronoVmDioxusBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let snap = DioxusWorkspaceSnapshot::new("ws-1", "ckpt-1", "dioxus:ws-1:k");
    let e = builder.fanout_platforms_cow("ws-1", &snap, &[]).await.err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t176_builder_destroy_all_on_empty() {
    let builder = ChronoVmDioxusBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(builder.destroy_all().await.is_ok());
    assert_eq!(builder.tracked_workspace_count().await, 0);
    assert_eq!(builder.tracked_snapshot_count().await, 0);
}

#[test]
fn t177_builder_name_and_accessors() {
    let builder = ChronoVmDioxusBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(DioxusKvmBuilder::builder_name(&builder), "chronovm-dioxus-builder");
    assert_eq!(builder.engine().config().template, "coding-agent");
    let arc = ChronoVmDioxusBuilder::arc(ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!()));
    assert_eq!(DioxusKvmBuilder::builder_name(&*arc), "chronovm-dioxus-builder");
}

#[tokio::test]
async fn t178_get_workspace_missing() {
    let builder = ChronoVmDioxusBuilder::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(builder.get_workspace("nope").await.is_none());
}

// ---------------------------------------------------------------------------
// exec response normalization
// ---------------------------------------------------------------------------

fn exec_response(json: &str) -> ExecResponse {
    serde_json::from_str(json).unwrap_or_else(|e| panic!("bad json: {e}"))
}

#[test]
fn t180_exec_response_toplevel_stdout() {
    let resp = exec_response(r#"{"stdout":"hi","exit_code":0}"#);
    let out = resp.into_outcome();
    // extract_exit_code normalizes trailing newline on non-empty stdout.
    assert_eq!(out.stdout, "hi\n");
    assert_eq!(out.exit_code, 0);
    assert!(out.is_success());
}

#[test]
fn t181_exec_response_daemon_clean_stdout_wins() {
    let resp = exec_response(
        r#"{"stdout":"top","daemon":{"clean_stdout":"clean","stdout":"dirty","stderr":"e","exit_code":0}}"#,
    );
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "clean\n");
    assert_eq!(out.stderr, "e");
}

#[test]
fn t182_exec_response_daemon_stdout_fallback() {
    let resp = exec_response(r#"{"daemon":{"stdout":"dirty"}}"#);
    assert_eq!(resp.into_outcome().stdout, "dirty\n");
}

#[test]
fn t183_exec_response_sentinel_drives_exit_code() {
    let resp = exec_response(r#"{"stdout":"ok\n__DIOXUS_CVM_EXIT__:42","exit_code":0}"#);
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 42);
}

#[test]
fn t184_exec_response_missing_fields_default() {
    let resp = exec_response("{}");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, UNKNOWN_EXIT_CODE);
    assert!(out.stdout.is_empty());
    assert!(out.stderr.is_empty());
}

#[test]
fn t185_create_request_serde_shape() {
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
fn t190_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn t191_error_variants_map_to_kinds() {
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
fn t192_error_display_messages() {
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
fn t193_missing_api_key_error_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("agent/trial"));
}

#[test]
fn t194_from_serde_json_error() {
    let e: Error = serde_json::from_str::<u8>("not a number").err().map_or(Error::MissingApiKey, Error::from);
    assert!(matches!(e, Error::Decode { .. }));
}

// ---------------------------------------------------------------------------
// derive_cache_key
// ---------------------------------------------------------------------------

#[test]
fn t200_derive_cache_key_deterministic() {
    let a = derive_cache_key(&[("Dioxus.toml", b"app".as_slice())]);
    let b = derive_cache_key(&[("Dioxus.toml", b"app".as_slice())]);
    assert_eq!(a, b);
    assert!(a.starts_with("fnv1a:"));
}

#[test]
fn t201_derive_cache_key_order_sensitive() {
    let a = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let b = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(a, b);
}

#[test]
fn t202_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}

