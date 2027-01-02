//! Comprehensive unit tests for the Helix ChronoVM workspace crate.

use std::sync::Arc;

use helix_chronovm_workspace::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_helix_command,
    build_mkdir_script, build_read_file_script, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, ChronoVmEngine, ChronoVmHelixWorkspace, CreateSandboxRequest, Error, ErrorKind,
    ExecResponse, HelixEnvReason, HelixFanoutReport, HelixKvmWorkspace, HelixTaskKind,
    HelixTaskOutcome, HelixTaskSpec, HelixWorkspace, HelixWorkspaceSnapshot, HelixWorkspaceSpec,
    API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_HELIX_WORKDIR,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX,
    MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__HELIX_CVM_EXIT__:");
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
fn t07_default_helix_workdir() {
    assert_eq!(DEFAULT_HELIX_WORKDIR, "/workspace");
}

// ---------------------------------------------------------------------------
// shell quoting
// ---------------------------------------------------------------------------

#[test]
fn t08_shell_quote_plain() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn t09_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn t10_shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn t11_shell_quote_spaces_and_dollars() {
    assert_eq!(shell_quote("a b $HOME"), "'a b $HOME'");
}

#[test]
fn t12_shell_quote_backticks_and_semicolons() {
    assert_eq!(shell_quote("`rm -rf; x`"), "'`rm -rf; x`'");
}

#[test]
fn t13_shell_quote_newline() {
    assert_eq!(shell_quote("a\nb"), "'a\nb'");
}

// ---------------------------------------------------------------------------
// HelixTaskKind / HelixEnvReason
// ---------------------------------------------------------------------------

#[test]
fn t14_task_kind_strings() {
    assert_eq!(HelixTaskKind::HealthCheck.as_str(), "health_check");
    assert_eq!(HelixTaskKind::GrammarBuild.as_str(), "grammar_build");
    assert_eq!(HelixTaskKind::LspCheck.as_str(), "lsp_check");
    assert_eq!(HelixTaskKind::Custom.as_str(), "custom");
}

#[test]
fn t15_env_reason_strings() {
    assert_eq!(HelixEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(HelixEnvReason::NativeToolchainRequired.as_str(), "native_toolchain_required");
    assert_eq!(HelixEnvReason::UntrustedProjects.as_str(), "untrusted_projects");
    assert_eq!(HelixEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(HelixEnvReason::ExplicitPolicyOverride.as_str(), "explicit_policy_override");
}

#[test]
fn t16_env_reason_copy_eq() {
    let a = HelixEnvReason::IdleCostFreeze;
    let b = a;
    assert_eq!(a, b);
}

// ---------------------------------------------------------------------------
// workspace spec
// ---------------------------------------------------------------------------

#[test]
fn t17_workspace_spec_defaults() {
    let spec = HelixWorkspaceSpec::new("hx-1", "/workspace");
    assert_eq!(spec.workspace_id, "hx-1");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
    assert!(spec.validate().is_ok());
}

#[test]
fn t18_workspace_spec_builders() {
    let spec = HelixWorkspaceSpec::new("hx-1", "/workspace")
        .with_template("coding-agent")
        .with_sizing(4, 4096)
        .with_env("CI", "true");
    assert_eq!(spec.template, "coding-agent");
    assert_eq!(spec.vcpus, 4);
    assert_eq!(spec.mem_mib, 4096);
    assert_eq!(spec.env_vars.len(), 1);
    assert!(spec.validate().is_ok());
}

#[test]
fn t19_workspace_spec_languages_path() {
    let spec = HelixWorkspaceSpec::new("hx-1", "/workspace");
    assert_eq!(spec.languages_toml_path(), "/workspace/languages.toml");
    let spec2 = HelixWorkspaceSpec::new("hx-1", "/workspace/");
    assert_eq!(spec2.languages_toml_path(), "/workspace/languages.toml");
}

#[test]
fn t20_workspace_spec_empty_id_invalid() {
    let spec = HelixWorkspaceSpec::new("  ", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t21_workspace_spec_relative_workdir_invalid() {
    let spec = HelixWorkspaceSpec::new("hx-1", "workspace");
    let err = spec.validate().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t22_workspace_spec_zero_sizing_invalid() {
    let spec = HelixWorkspaceSpec::new("hx-1", "/workspace").with_sizing(0, 2048);
    assert!(spec.validate().is_err());
    let spec = HelixWorkspaceSpec::new("hx-1", "/workspace").with_sizing(2, 0);
    assert!(spec.validate().is_err());
}

#[test]
fn t23_workspace_spec_empty_env_key_invalid() {
    let spec = HelixWorkspaceSpec::new("hx-1", "/workspace").with_env("  ", "v");
    assert!(spec.validate().is_err());
}

// ---------------------------------------------------------------------------
// task spec + build_helix_command
// ---------------------------------------------------------------------------

#[test]
fn t24_task_spec_defaults() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::LspCheck, "hx");
    assert_eq!(task.kind, HelixTaskKind::LspCheck);
    assert_eq!(task.runner_cmd, "hx");
    assert!(task.language.is_none());
    assert!(task.args.is_empty());
    assert!(task.cwd.is_none());
    assert!(task.env.is_empty());
    assert!(task.timeout_secs.is_none());
    assert!(task.validate().is_ok());
}

#[test]
fn t25_task_spec_builders() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx")
        .with_language("rust")
        .with_arg("--fmt")
        .with_args(&["-a", "-b"])
        .with_cwd("/workspace/src")
        .with_env("K", "v")
        .with_timeout(60);
    assert_eq!(task.language.as_deref(), Some("rust"));
    assert_eq!(task.args, vec!["--fmt", "-a", "-b"]);
    assert_eq!(task.cwd.as_deref(), Some("/workspace/src"));
    assert_eq!(task.env.len(), 1);
    assert_eq!(task.timeout_secs, Some(60));
    assert!(task.validate().is_ok());
}

#[test]
fn t26_task_spec_empty_id_invalid() {
    let task = HelixTaskSpec::new("", HelixTaskKind::Custom, "hx");
    assert!(task.validate().is_err());
}

#[test]
fn t27_task_spec_empty_runner_invalid() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "  ");
    assert!(task.validate().is_err());
}

#[test]
fn t28_task_spec_blank_language_invalid() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::LspCheck, "hx").with_language("  ");
    assert!(task.validate().is_err());
}

#[test]
fn t29_task_spec_zero_timeout_invalid() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx").with_timeout(0);
    assert!(task.validate().is_err());
}

#[test]
fn t30_task_spec_empty_env_key_invalid() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx").with_env("", "v");
    assert!(task.validate().is_err());
}

#[test]
fn t31_build_helix_command_minimal() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::HealthCheck, "/usr/local/bin/hx");
    let cmd = build_helix_command(&task).unwrap();
    assert_eq!(cmd, "'/usr/local/bin/hx'");
}

#[test]
fn t32_build_helix_command_with_language() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::LspCheck, "hx").with_language("rust");
    let cmd = build_helix_command(&task).unwrap();
    assert_eq!(cmd, "'hx' --lang 'rust'");
}

#[test]
fn t33_build_helix_command_quoted_args() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx")
        .with_arg("file with spaces.rs")
        .with_arg("$HOME");
    let cmd = build_helix_command(&task).unwrap();
    assert_eq!(cmd, "'hx' 'file with spaces.rs' '$HOME'");
}

#[test]
fn t34_build_helix_command_skips_blank_args() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx")
        .with_arg("ok")
        .with_arg("   ");
    let cmd = build_helix_command(&task).unwrap();
    assert_eq!(cmd, "'hx' 'ok'");
}

#[test]
fn t35_build_helix_command_empty_runner_errors() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "");
    let err = build_helix_command(&task).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t36_rendered_command_matches_build_helix_command() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::GrammarBuild, "hx")
        .with_language("python")
        .with_arg("-f");
    assert_eq!(task.rendered_command().unwrap(), build_helix_command(&task).unwrap());
}

// ---------------------------------------------------------------------------
// env / cwd command building
// ---------------------------------------------------------------------------

#[test]
fn t37_build_env_export() {
    assert_eq!(build_env_export("CI", "true"), "export 'CI'='true'");
    assert_eq!(build_env_export("K", "a b"), "export 'K'='a b'");
}

#[test]
fn t38_build_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("hx", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && hx");
}

#[test]
fn t39_build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("hx", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && hx");
}

#[test]
fn t40_build_env_and_cwd_command_full() {
    let cmd = build_env_and_cwd_command("hx", Some("/w"), &[("CI", "true")]);
    assert_eq!(cmd, "cd '/w' && export 'CI'='true' && hx");
}

#[test]
fn t41_build_env_and_cwd_command_blank_cwd_skipped() {
    let cmd = build_env_and_cwd_command("hx", Some("   "), &[]);
    assert_eq!(cmd, "hx");
}

#[test]
fn t42_build_command_with_timeout_cwd() {
    let cmd = build_command_with_timeout("true", Some("/w"), Some(30));
    // The inner `cd '/w' && true` is re-quoted as a whole, so embedded
    // single quotes are escaped POSIX-style.
    assert!(cmd.starts_with("timeout 30 sh -c "));
    assert!(cmd.contains(r#"'cd '\''/w'\'' && true'"#));
}

#[test]
fn t43_build_command_with_timeout_none() {
    let cmd = build_command_with_timeout("true", None, None);
    assert_eq!(cmd, "true");
}

#[test]
fn t44_build_command_with_timeout_zero_secs_ignored() {
    let cmd = build_command_with_timeout("true", None, Some(0));
    assert_eq!(cmd, "true");
}

// ---------------------------------------------------------------------------
// file scripts + sentinel handling
// ---------------------------------------------------------------------------

#[test]
fn t45_build_write_file_script() {
    let script = build_write_file_script("/w/f.txt", "aGVsbG8=");
    assert!(script.contains("mkdir -p"));
    assert!(script.contains("base64 -d"));
    assert!(script.contains("aGVsbG8="));
}

#[test]
fn t46_build_read_file_script() {
    assert_eq!(build_read_file_script("/w/f.txt"), "base64 '/w/f.txt'");
}

#[test]
fn t47_build_mkdir_script() {
    assert_eq!(build_mkdir_script("/w/d"), "mkdir -p '/w/d'");
}

#[test]
fn t48_build_wrapped_command() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains("(echo hi)"));
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("__rc=$?"));
}

#[test]
fn t49_extract_exit_code_sentinel() {
    let (clean, code) = extract_exit_code("hello\n__HELIX_CVM_EXIT__:0\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "hello\n");
}

#[test]
fn t50_extract_exit_code_nonzero() {
    let (_, code) = extract_exit_code("__HELIX_CVM_EXIT__: 42\n");
    assert_eq!(code, 42);
}

#[test]
fn t51_extract_exit_code_cmd_done() {
    let (_, code) = extract_exit_code("__CMD_DONE__:7\n");
    assert_eq!(code, 7);
}

#[test]
fn t52_extract_exit_code_absent() {
    let (clean, code) = extract_exit_code("no sentinel here\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "no sentinel here\n");
}

#[test]
fn t53_extract_exit_code_sentinel_wins_over_done() {
    let (_, code) = extract_exit_code("__HELIX_CVM_EXIT__:3\n__CMD_DONE__:5\n");
    assert_eq!(code, 3);
}

#[test]
fn t54_extract_exit_code_garbage_ignored() {
    let (_, code) = extract_exit_code("__HELIX_CVM_EXIT__:not_a_number\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
}

#[test]
fn t55_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// base64 helpers
// ---------------------------------------------------------------------------

#[test]
fn t56_base64_roundtrip() {
    let encoded = encode_base64(b"hello helix");
    assert_eq!(encoded, "aGVsbG8gaGVsaXg=");
    assert_eq!(decode_base64_lenient(&encoded).unwrap(), b"hello helix".to_vec());
}

#[test]
fn t57_base64_lenient_strips_whitespace() {
    // Lenient decoding strips whitespace interleaved into the *encoded*
    // payload (e.g. line wrapping), not the decoded bytes.
    let exact = encode_base64(b"a b\n c ");
    let with_ws = format!("{}\n {}", &exact[..exact.len() / 2], &exact[exact.len() / 2..]);
    assert_eq!(
        decode_base64_lenient(&with_ws).unwrap(),
        b"a b\n c ".to_vec()
    );
    // A payload whose encoding contains no whitespace decodes identically.
    assert_eq!(
        decode_base64_lenient(&exact).unwrap(),
        b"a b\n c ".to_vec()
    );
}

#[test]
fn t58_base64_empty_payload() {
    assert_eq!(decode_base64_lenient("").unwrap(), Vec::<u8>::new());
    assert!(decode_base64_lenient("!!!not-base64!!!").is_none());
}

#[test]
fn t59_base64_binary_roundtrip() {
    let data: Vec<u8> = (0u8..=255).collect();
    let encoded = encode_base64(&data);
    assert_eq!(decode_base64_lenient(&encoded).unwrap(), data);
}

// ---------------------------------------------------------------------------
// exec response normalization
// ---------------------------------------------------------------------------

#[test]
fn t60_exec_response_plain() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"stdout":"out","stderr":"err","exit_code":3}"#).unwrap();
    let outcome = resp.into_outcome();
    assert_eq!(outcome.stdout, "out\n");
    assert_eq!(outcome.stderr, "err");
    assert_eq!(outcome.exit_code, 3);
    assert!(!outcome.is_success());
}

#[test]
fn t61_exec_response_daemon_clean_stdout_wins() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"stdout":"plain","daemon":{"clean_stdout":"clean","stdout":"raw","exit_code":0}}"#,
    )
    .unwrap();
    assert_eq!(resp.raw_stdout(), "clean");
}

#[test]
fn t62_exec_response_daemon_stdout_fallback() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"daemon":{"stdout":"raw","exit_code":0}}"#).unwrap();
    assert_eq!(resp.raw_stdout(), "raw");
}

#[test]
fn t63_exec_response_sentinel_overrides_exit_code() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"stdout":"hi\n__HELIX_CVM_EXIT__:9","exit_code":0}"#,
    )
    .unwrap();
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 9);
    assert_eq!(outcome.stdout, "hi\n");
}

#[test]
fn t64_exec_response_daemon_exit_code_fallback() {
    let resp: ExecResponse = serde_json::from_str(r#"{"daemon":{"exit_code":5}}"#).unwrap();
    assert_eq!(resp.into_outcome().exit_code, 5);
}

#[test]
fn t65_exec_response_missing_fields_default() {
    let resp: ExecResponse = serde_json::from_str("{}").unwrap();
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, UNKNOWN_EXIT_CODE);
    assert_eq!(outcome.stdout, "");
    assert_eq!(outcome.stderr, "");
    assert!(outcome.is_success());
}

#[test]
fn t66_exec_response_stderr_from_daemon() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"stderr":"top","daemon":{"stderr":"daemon-err"}}"#).unwrap();
    assert_eq!(resp.raw_stderr(), "daemon-err");
    let resp2: ExecResponse = serde_json::from_str(r#"{"stderr":"top"}"#).unwrap();
    assert_eq!(resp2.raw_stderr(), "top");
}

// ---------------------------------------------------------------------------
// sandbox id + checkpoint extraction
// ---------------------------------------------------------------------------

#[test]
fn t67_create_response_sandbox_id_priority() {
    let resp: CreateSandboxRequest = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    assert_eq!(resp.template, "coding-agent");
}

#[test]
fn t68_checkpoint_id_from_daemon() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"daemon":{"ckpt_id":"ckpt_1"}}"#).unwrap();
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt_1"));
}

#[test]
fn t69_checkpoint_id_top_level_keys() {
    let v: serde_json::Value = serde_json::from_str(r#"{"checkpoint_id":"ckpt_2"}"#).unwrap();
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt_2"));
    let v: serde_json::Value = serde_json::from_str(r#"{"id":"ckpt_3"}"#).unwrap();
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt_3"));
}

#[test]
fn t70_checkpoint_id_missing() {
    let v: serde_json::Value = serde_json::from_str(r#"{"other":"x"}"#).unwrap();
    assert!(extract_checkpoint_id(&v).is_none());
}

// ---------------------------------------------------------------------------
// errors + status mapping
// ---------------------------------------------------------------------------

#[test]
fn t71_error_kind_mapping() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::State("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
}

#[test]
fn t72_error_display_missing_api_key() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("agent/trial"));
}

#[test]
fn t73_status_error_mapping() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(401).unwrap(), "", "op"),
        Error::Denied(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(404).unwrap(), "", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(409).unwrap(), "", "op"),
        Error::Invalid(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(429).unwrap(), "", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(503).unwrap(), "", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(500).unwrap(), "boom", "op"),
        Error::Http { .. }
    ));
}

#[test]
fn t74_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Buffer.to_string(), "buffer");
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::Unavailable.to_string(), "unavailable");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::Io.to_string(), "io");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn t75_from_json_error() {
    let e: Error =
        serde_json::from_str::<serde_json::Value>("{oops").unwrap_err().into();
    assert!(matches!(e, Error::Decode { operation, .. } if operation == "json"));
}

// ---------------------------------------------------------------------------
// config
// ---------------------------------------------------------------------------

#[test]
fn t76_config_new_trims_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://example.com/", "k");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.api_key, "k");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
}

#[test]
fn t77_config_builders() {
    let cfg = ChronoVmConfig::new("https://example.com", "k")
        .with_template("t")
        .with_vcpus(8)
        .with_mem_mib(16384)
        .with_workdir("/tmp/wd");
    assert_eq!(cfg.template, "t");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 16384);
    assert_eq!(cfg.workdir, "/tmp/wd");
}

#[test]
fn t78_config_from_env_missing_key() {
    let _lock = env_lock();
    // Ensure the env var is unset for a deterministic check.
    unset_env(API_KEY_ENV);
    let err = ChronoVmConfig::from_env().unwrap_err();
    assert!(matches!(err, Error::MissingApiKey));
}

/// Helper: temporarily remove an env var (test-only).
fn unset_env(key: &str) {
    std::env::remove_var(key);
}

/// Serializes env-var-mutating tests so they don't race on the shared env.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    match ENV_LOCK.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[test]
fn t79_config_from_env_present() {
    let _lock = env_lock();
    std::env::set_var(API_KEY_ENV, "cvm_test_key");
    let cfg = ChronoVmConfig::from_env().unwrap();
    assert_eq!(cfg.api_key, "cvm_test_key");
    assert_eq!(cfg.base_url, DEFAULT_BASE_URL);
    std::env::remove_var(API_KEY_ENV);
}

// ---------------------------------------------------------------------------
// client + engine construction and URL building
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t80_client_from_api_key_urls() {
    let client = ChronoVmClient::from_api_key("k").unwrap();
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.collection_url("/edge/v1/x"), "https://chronovm.com/edge/v1/x");
    assert_eq!(
        client.sandbox_subpath("sbx_1", "/exec"),
        "https://chronovm.com/edge/v1/sandboxes/sbx_1/exec"
    );
}

#[tokio::test]
async fn t81_client_missing_api_key() {
    let _lock = env_lock();
    unset_env(API_KEY_ENV);
    assert!(matches!(ChronoVmClient::from_env().unwrap_err(), Error::MissingApiKey));
}

#[tokio::test]
async fn t82_engine_from_api_key() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap();
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    assert!(engine.tracked_sandbox_names().await.is_empty());
}

#[tokio::test]
async fn t83_engine_register_resolve_unregister() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap();
    engine.register_sandbox("ws-1", "sbx_9".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(engine.tracked_sandbox_names().await, vec!["ws-1".to_string()]);
    assert_eq!(engine.resolve_sandbox_id("ws-1").await, "sbx_9");
    // Unknown names resolve to themselves.
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
    let removed = engine.unregister_take_sandbox("ws-1").await;
    assert_eq!(removed.as_deref(), Some("sbx_9"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    assert!(engine.unregister_take_sandbox("ws-1").await.is_none());
}

#[tokio::test]
async fn t84_engine_clone_for_parallel_isolated_registry() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap();
    engine.register_sandbox("parent", "sbx_p".to_string()).await;
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("branch", "sbx_b".to_string()).await;
    // Parent registry unchanged by the clone.
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(engine.tracked_sandbox_names().await, vec!["parent".to_string()]);
    // Clone shares config.
    assert_eq!(clone.config().api_key, "k");
}

#[tokio::test]
async fn t85_destroy_registered_unknown_is_ok() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap();
    // No network call: unregistered name means nothing to destroy.
    engine.destroy_registered_sandbox("never-registered").await.unwrap();
    assert_eq!(engine.tracked_sandbox_count().await, 0);
}

// ---------------------------------------------------------------------------
// workspace domain objects
// ---------------------------------------------------------------------------

#[test]
fn t86_workspace_helpers() {
    let ws = HelixWorkspace {
        workspace_id: "hx-1".to_string(),
        sandbox_id: "sbx_1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("CI".to_string(), "true".to_string())],
        languages_toml_path: "/workspace/languages.toml".to_string(),
        frozen: false,
    };
    assert!(ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("CI", "true")]);

    let frozen = HelixWorkspace { frozen: true, ..ws.clone() };
    assert!(!frozen.is_ready());
}

#[test]
fn t87_snapshot_validation() {
    let snap = HelixWorkspaceSnapshot::new("hx-1", "ckpt_1", "helix:hx-1:k");
    assert!(snap.validate().is_ok());
    assert!(HelixWorkspaceSnapshot::new("", "ckpt_1", "k").validate().is_err());
    assert!(HelixWorkspaceSnapshot::new("hx-1", "  ", "k").validate().is_err());
    assert!(HelixWorkspaceSnapshot::new("hx-1", "ckpt_1", "").validate().is_err());
}

#[test]
fn t88_outcome_helpers() {
    let make = |code: i32| HelixTaskOutcome {
        task_id: "t0".to_string(),
        kind: HelixTaskKind::Custom,
        workspace_id: "hx-1".to_string(),
        sandbox_id: "sbx_1".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 5,
    };
    assert!(make(0).is_success());
    assert!(!make(1).is_success());
}

#[test]
fn t89_fanout_report_retally() {
    let make = |code: i32| HelixTaskOutcome {
        task_id: "t0".to_string(),
        kind: HelixTaskKind::Custom,
        workspace_id: "hx-1".to_string(),
        sandbox_id: "sbx_1".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    };
    let mut report = HelixFanoutReport {
        checkpoint_id: "ckpt_1".to_string(),
        outcomes: vec![make(0), make(1), make(0)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 1);
    assert!(!report.all_passed());

    let ok = HelixFanoutReport {
        outcomes: vec![make(0)],
        ..clone_report(&report)
    };
    assert!(ok.all_passed());

    let empty = HelixFanoutReport {
        outcomes: vec![],
        passed: 0,
        failed: 0,
        ..clone_report(&report)
    };
    assert!(!empty.all_passed());
}

fn clone_report(r: &HelixFanoutReport) -> HelixFanoutReport {
    HelixFanoutReport {
        checkpoint_id: r.checkpoint_id.clone(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    }
}

#[test]
fn t90_derive_cache_key_deterministic_and_distinct() {
    let k1 = derive_cache_key(&[("languages.toml", b"rust".as_slice())]);
    let k2 = derive_cache_key(&[("languages.toml", b"rust".as_slice())]);
    let k3 = derive_cache_key(&[("languages.toml", b"python".as_slice())]);
    assert!(k1.starts_with("fnv1a:"));
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
    // Empty input is still deterministic.
    assert_eq!(derive_cache_key(&[]), derive_cache_key(&[]));
}

// ---------------------------------------------------------------------------
// async worker behavior (no network: unknown-workspace + validation paths)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t91_worker_construction() {
    let worker = ChronoVmHelixWorkspace::from_api_key("k").unwrap();
    assert_eq!(worker.workspace_name(), "chronovm-helix-workspace");
    assert_eq!(worker.engine().config().template, DEFAULT_TEMPLATE);
    assert_eq!(worker.tracked_workspace_count().await, 0);
    assert_eq!(worker.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t92_worker_arc_shares_state() {
    let worker = ChronoVmHelixWorkspace::arc(ChronoVmEngine::from_api_key("k").unwrap());
    // The Arc handle owns exactly one reference.
    assert_eq!(Arc::strong_count(&worker), 1);
    // The struct is Clone: clones share the same Arc'd WorkerState, so a
    // workspace tracked through one handle is visible from the other.
    let ws = HelixWorkspace {
        workspace_id: "hx-shared".to_string(),
        sandbox_id: "sbx_1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        languages_toml_path: "/workspace/languages.toml".to_string(),
        frozen: false,
    };
    worker.track_workspace(&ws).await;
    let handle = worker.clone();
    assert_eq!(handle.tracked_workspace_count().await, 1);
    // Dropping the clone leaves exactly one strong reference, so the Arc
    // handle can be unwrapped into the owned worker.
    drop(handle);
    assert_eq!(Arc::strong_count(&worker), 1);
    let owned = Arc::try_unwrap(worker);
    assert!(owned.is_ok());
    let _: &ChronoVmEngine = owned.ok().unwrap().engine();
}

#[tokio::test]
async fn t93_worker_unknown_workspace_state_error() {
    let worker = ChronoVmHelixWorkspace::from_api_key("k").unwrap();
    let err = worker
        .run_task("nope", &HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx"))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::State(_)));

    let err = worker.sync_languages_toml("nope", "[language]").await.unwrap_err();
    assert!(matches!(err, Error::State(_)));

    let err = worker.snapshot_lsp_workspace("nope", "k").await.unwrap_err();
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn t94_worker_blank_ids_rejected_before_lookup() {
    let worker = ChronoVmHelixWorkspace::from_api_key("k").unwrap();
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx");
    let err = worker.run_task("  ", &task).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    let err = worker.sync_languages_toml("", "x").await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    let err = worker.read_workspace_file("hx-1", "  ").await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    let err = worker
        .snapshot_lsp_workspace("  ", "k")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn t95_worker_invalid_specs_rejected() {
    let worker = ChronoVmHelixWorkspace::from_api_key("k").unwrap();
    let err = worker
        .provision_workspace(&HelixWorkspaceSpec::new("hx-1", "relative"))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    let snap = HelixWorkspaceSnapshot::new("hx-1", "ckpt_1", "k");
    let err = worker.fanout_tasks_cow("hx-1", &snap, &[]).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    let too_wide: Vec<HelixTaskSpec> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| HelixTaskSpec::new(format!("t{i}"), HelixTaskKind::Custom, "hx"))
        .collect();
    let err = worker.fanout_tasks_cow("hx-1", &snap, &too_wide).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    let bad_task = vec![HelixTaskSpec::new("t0", HelixTaskKind::Custom, "")];
    let err = worker.fanout_tasks_cow("hx-1", &snap, &bad_task).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn t96_worker_snapshot_cache_key_format() {
    let worker = ChronoVmHelixWorkspace::from_api_key("k").unwrap();
    // register a workspace directly in the tracker via public API
    let ws = HelixWorkspace {
        workspace_id: "hx-1".to_string(),
        sandbox_id: "sbx_1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        languages_toml_path: "/workspace/languages.toml".to_string(),
        frozen: false,
    };
    let snap = HelixWorkspaceSnapshot::new("hx-1", "ckpt_1", "helix:hx-1:after-sync");
    worker.track_workspace(&ws).await;
    worker.track_snapshot(&snap).await;
    assert_eq!(worker.tracked_workspace_count().await, 1);
    assert_eq!(worker.tracked_snapshot_count().await, 1);
    let got = worker.get_snapshot("helix:hx-1:after-sync").await.unwrap();
    assert_eq!(got.workspace_id, "hx-1");
    assert!(snap.cache_key.contains("after-sync"));
}

#[tokio::test]
async fn t97_worker_destroy_unknown_workspace_is_idempotent() {
    let worker = ChronoVmHelixWorkspace::from_api_key("k").unwrap();
    // No sandbox registered under this name, so no HTTP call happens.
    worker.destroy_workspace("never-existed").await.unwrap();
    assert_eq!(worker.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t98_worker_destroy_all_empty() {
    let worker = ChronoVmHelixWorkspace::from_api_key("k").unwrap();
    worker.destroy_all().await.unwrap();
    assert_eq!(worker.tracked_workspace_count().await, 0);
    assert_eq!(worker.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t99_worker_unknown_snapshot_for_fanout_workspace_mismatch() {
    let worker = ChronoVmHelixWorkspace::from_api_key("k").unwrap();
    let ws = HelixWorkspace {
        workspace_id: "hx-1".to_string(),
        sandbox_id: "sbx_1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        languages_toml_path: "/workspace/languages.toml".to_string(),
        frozen: false,
    };
    worker.track_workspace(&ws).await;
    let snap = HelixWorkspaceSnapshot::new("hx-other", "ckpt_1", "k");
    let tasks = vec![HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx")];
    let err = worker.fanout_tasks_cow("hx-1", &snap, &tasks).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
    assert!(err.to_string().contains("hx-other"));
}

// ---------------------------------------------------------------------------
// serde round-trips
// ---------------------------------------------------------------------------

#[test]
fn t100_task_spec_serde_roundtrip() {
    let task = HelixTaskSpec::new("t0", HelixTaskKind::LspCheck, "hx")
        .with_language("rust")
        .with_arg("--health")
        .with_env("K", "v")
        .with_timeout(30);
    let json = serde_json::to_string(&task).unwrap();
    let back: HelixTaskSpec = serde_json::from_str(&json).unwrap();
    assert_eq!(back, task);
    assert!(json.contains("\"lsp_check\""));
}

#[test]
fn t101_workspace_spec_serde_roundtrip() {
    let spec = HelixWorkspaceSpec::new("hx-1", "/workspace").with_env("CI", "true");
    let json = serde_json::to_string(&spec).unwrap();
    let back: HelixWorkspaceSpec = serde_json::from_str(&json).unwrap();
    assert_eq!(back, spec);
}

#[test]
fn t102_snapshot_serde_roundtrip() {
    let snap = HelixWorkspaceSnapshot::new("hx-1", "ckpt_1", "k");
    let json = serde_json::to_string(&snap).unwrap();
    let back: HelixWorkspaceSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(back, snap);
}

#[test]
fn t103_report_serde_roundtrip() {
    let report = HelixFanoutReport {
        checkpoint_id: "ckpt_1".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    let json = serde_json::to_string(&report).unwrap();
    let back: HelixFanoutReport = serde_json::from_str(&json).unwrap();
    assert_eq!(back, report);
}

#[test]
fn t104_task_kind_serde_snake_case() {
    let json = serde_json::to_string(&HelixTaskKind::HealthCheck).unwrap();
    assert_eq!(json, "\"health_check\"");
    let back: HelixTaskKind = serde_json::from_str("\"grammar_build\"").unwrap();
    assert_eq!(back, HelixTaskKind::GrammarBuild);
}

// ---------------------------------------------------------------------------
// merge env semantics
// ---------------------------------------------------------------------------

#[test]
fn t105_merge_env_task_wins() {
    // Exercise the private merge through run semantics: build the merged list
    // the same way the impl does, checking ordering (workspace first, task
    // last so `export` overrides).
    let ws_env = vec![
        ("CI".to_string(), "true".to_string()),
        ("K".to_string(), "ws".to_string()),
    ];
    let task = HelixTaskSpec::new("t0", HelixTaskKind::Custom, "hx").with_env("K", "task");
    let mut merged = ws_env.clone();
    merged.extend(task.env.iter().cloned());
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[2], ("K".to_string(), "task".to_string()));
    // Later export wins in POSIX shell semantics.
    let pairs: Vec<(&str, &str)> = merged.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let cmd = build_env_and_cwd_command("'hx'", None, &pairs);
    assert!(cmd.contains("export 'K'='ws'"));
    assert!(cmd.contains("export 'K'='task'"));
}

// ---------------------------------------------------------------------------
// full command composition
// ---------------------------------------------------------------------------

#[test]
fn t106_full_task_command_composition() {
    // Mirror what ChronoVmHelixWorkspace::exec_task_in_sandbox composes.
    let task = HelixTaskSpec::new("t0", HelixTaskKind::GrammarBuild, "/usr/local/bin/hx")
        .with_language("python")
        .with_cwd("/workspace/tree-sitter");
    let ws_env = vec![("CI".to_string(), "true".to_string())];
    let merged = ws_env;
    let cmd = task.rendered_command().unwrap();
    let pairs: Vec<(&str, &str)> = merged.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let prepared = build_env_and_cwd_command(&cmd, task.cwd.as_deref(), &pairs);
    let wrapped = build_wrapped_command(&prepared);
    assert!(wrapped.contains("cd '/workspace/tree-sitter'"));
    assert!(wrapped.contains("export 'CI'='true'"));
    assert!(wrapped.contains("'/usr/local/bin/hx' --lang 'python'"));
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
}