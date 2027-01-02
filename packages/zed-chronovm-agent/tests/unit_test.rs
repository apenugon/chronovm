use zed_chronovm_agent::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    shell_quote, ChronoVmConfig, ChronoVmEngine, ChronoVmZedBackend,
    CreateSandboxRequest, Error, ErrorKind, ExecOutcome, ZedAgentBackend, ZedAgentCommand,
    ZedBranchOutcome, ZedBranchSpec, ZedToolResult, ZedWorkspace, ZedWorkspaceReason,
    ZedWorkspaceSpec, API_KEY_ENV, DEFAULT_BASE_URL, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn backend() -> ChronoVmZedBackend {
    ChronoVmZedBackend::new(engine())
}

fn sample_spec() -> ZedWorkspaceSpec {
    ZedWorkspaceSpec::new("ws-1", "/workspace")
        .with_reason(ZedWorkspaceReason::SpeculativeEditBranching)
        .with_env("RUSTFLAGS", "-C target-cpu=native")
}

fn sample_workspace() -> ZedWorkspace {
    ZedWorkspace {
        workspace_id: "ws-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        project_root: "/workspace".to_string(),
        reason: ZedWorkspaceReason::NativeToolchainRequired,
        env: vec![("RUSTFLAGS".to_string(), "-C target-cpu=native".to_string())],
        frozen: false,
    }
}

// ---------------------------------------------------------------------------
// ZedWorkspaceReason tests
// ---------------------------------------------------------------------------

#[test]
fn workspace_reason_speculative_edit_branching() {
    assert_eq!(
        ZedWorkspaceReason::SpeculativeEditBranching.as_str(),
        "speculative_edit_branching"
    );
}

#[test]
fn workspace_reason_native_toolchain() {
    assert_eq!(
        ZedWorkspaceReason::NativeToolchainRequired.as_str(),
        "native_toolchain_required"
    );
}

#[test]
fn workspace_reason_durable_remote_session() {
    assert_eq!(
        ZedWorkspaceReason::DurableRemoteSession.as_str(),
        "durable_remote_session"
    );
}

#[test]
fn workspace_reason_idle_cost_freeze() {
    assert_eq!(
        ZedWorkspaceReason::IdleCostFreeze.as_str(),
        "idle_cost_freeze"
    );
}

#[test]
fn workspace_reason_explicit_override() {
    assert_eq!(
        ZedWorkspaceReason::ExplicitPolicyOverride.as_str(),
        "explicit_policy_override"
    );
}

// ---------------------------------------------------------------------------
// ZedWorkspaceSpec tests
// ---------------------------------------------------------------------------

#[test]
fn spec_new_uses_defaults() {
    let spec = ZedWorkspaceSpec::new("ws-1", "/workspace");
    assert_eq!(spec.workspace_id, "ws-1");
    assert_eq!(spec.project_root, "/workspace");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env.is_empty());
}

#[test]
fn spec_default_reason_is_native_toolchain() {
    let spec = ZedWorkspaceSpec::new("ws-1", "/workspace");
    assert_eq!(spec.reason, ZedWorkspaceReason::NativeToolchainRequired);
}

#[test]
fn spec_builder_chain() {
    let spec = sample_spec()
        .with_template("rust-nightly")
        .with_sizing(4, 8192);
    assert_eq!(spec.template, "rust-nightly");
    assert_eq!(spec.vcpus, 4);
    assert_eq!(spec.mem_mib, 8192);
    assert_eq!(spec.env.len(), 1);
}

#[test]
fn spec_env_appends_multiple_vars() {
    let spec = sample_spec().with_env("A", "1").with_env("B", "2");
    assert_eq!(spec.env.len(), 3);
    assert_eq!(spec.env[2], ("B".to_string(), "2".to_string()));
}

#[test]
fn spec_validate_accepts_good_spec() {
    assert!(sample_spec().validate().is_ok());
}

#[test]
fn spec_validate_rejects_empty_workspace_id() {
    let spec = ZedWorkspaceSpec::new("  ", "/workspace");
    let err = spec.validate().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("workspace_id"));
}

#[test]
fn spec_validate_rejects_relative_project_root() {
    let spec = ZedWorkspaceSpec::new("ws-1", "workspace");
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("project_root"));
}

#[test]
fn spec_validate_accepts_root_project_root() {
    let spec = ZedWorkspaceSpec::new("ws-1", "/");
    assert!(spec.validate().is_ok());
}

#[test]
fn spec_validate_rejects_empty_template() {
    let spec = ZedWorkspaceSpec::new("ws-1", "/workspace").with_template("   ");
    assert!(spec.validate().is_err());
}

#[test]
fn spec_validate_rejects_zero_vcpus() {
    let spec = ZedWorkspaceSpec::new("ws-1", "/workspace").with_sizing(0, 2048);
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("vcpus"));
}

#[test]
fn spec_validate_rejects_zero_mem() {
    let spec = ZedWorkspaceSpec::new("ws-1", "/workspace").with_sizing(2, 0);
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("mem_mib"));
}

#[test]
fn spec_validate_rejects_empty_env_key() {
    let spec = sample_spec().with_env(" ", "v");
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("env keys"));
}

// ---------------------------------------------------------------------------
// ZedAgentCommand tests
// ---------------------------------------------------------------------------

#[test]
fn command_new_minimal() {
    let cmd = ZedAgentCommand::new("cargo test");
    assert_eq!(cmd.command, "cargo test");
    assert!(cmd.cwd.is_none());
    assert!(cmd.env.is_empty());
    assert!(cmd.timeout_secs.is_none());
    assert!(cmd.validate().is_ok());
}

#[test]
fn command_builder_chain() {
    let cmd = ZedAgentCommand::new("cargo build")
        .with_cwd("/workspace")
        .with_env("RUSTFLAGS", "-C opt-level=3")
        .with_timeout(120);
    assert_eq!(cmd.cwd.as_deref(), Some("/workspace"));
    assert_eq!(cmd.env.len(), 1);
    assert_eq!(cmd.timeout_secs, Some(120));
}

#[test]
fn command_render_bare() {
    let cmd = ZedAgentCommand::new("echo hi");
    assert_eq!(cmd.rendered_command(), "echo hi");
}

#[test]
fn command_render_with_cwd() {
    let cmd = ZedAgentCommand::new("pwd").with_cwd("/workspace/sub dir");
    assert_eq!(cmd.rendered_command(), "cd '/workspace/sub dir' && pwd");
}

#[test]
fn command_render_with_env() {
    let cmd = ZedAgentCommand::new("printenv X").with_env("X", "val with spaces");
    assert_eq!(
        cmd.rendered_command(),
        "export 'X'='val with spaces' && printenv X"
    );
}

#[test]
fn command_render_cwd_then_env_then_cmd() {
    let cmd = ZedAgentCommand::new("make")
        .with_cwd("/workspace")
        .with_env("CC", "clang");
    assert_eq!(
        cmd.rendered_command(),
        "cd '/workspace' && export 'CC'='clang' && make"
    );
}

#[test]
fn command_render_dollar_sign_is_quoted_literally() {
    let cmd = ZedAgentCommand::new("echo $HOME").with_env("GREETING", "$USER!");
    assert_eq!(
        cmd.rendered_command(),
        "export 'GREETING'='$USER!' && echo $HOME"
    );
}

#[test]
fn command_render_empty_cwd_is_skipped() {
    let cmd = ZedAgentCommand::new("ls").with_cwd("   ");
    assert_eq!(cmd.rendered_command(), "ls");
}

#[test]
fn command_validate_rejects_empty_command() {
    let cmd = ZedAgentCommand::new("   ");
    let err = cmd.validate().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("command"));
}

#[test]
fn command_validate_rejects_empty_env_key() {
    let cmd = ZedAgentCommand::new("ls").with_env("", "v");
    assert!(cmd.validate().is_err());
}

#[test]
fn command_validate_rejects_zero_timeout() {
    let cmd = ZedAgentCommand::new("ls").with_timeout(0);
    let err = cmd.validate().unwrap_err();
    assert!(err.to_string().contains("timeout"));
}

#[test]
fn command_validate_accepts_positive_timeout() {
    assert!(ZedAgentCommand::new("ls").with_timeout(1).validate().is_ok());
}

// ---------------------------------------------------------------------------
// ZedToolResult tests
// ---------------------------------------------------------------------------

#[test]
fn tool_result_success() {
    let r = ZedToolResult {
        workspace_id: "ws-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
    };
    assert!(r.is_success());
}

#[test]
fn tool_result_failure() {
    let r = ZedToolResult {
        workspace_id: "ws-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: 101,
        stdout: String::new(),
        stderr: "error".to_string(),
    };
    assert!(!r.is_success());
}

// ---------------------------------------------------------------------------
// ZedWorkspace tests
// ---------------------------------------------------------------------------

#[test]
fn workspace_ready_when_live() {
    let ws = sample_workspace();
    assert!(ws.is_ready());
}

#[test]
fn workspace_not_ready_when_frozen() {
    let mut ws = sample_workspace();
    ws.frozen = true;
    assert!(!ws.is_ready());
}

#[test]
fn workspace_env_pairs_borrowed() {
    let ws = sample_workspace();
    let pairs = ws.env_pairs();
    assert_eq!(pairs, vec![("RUSTFLAGS", "-C target-cpu=native")]);
}

// ---------------------------------------------------------------------------
// ZedBranchSpec / ZedBranchOutcome tests
// ---------------------------------------------------------------------------

#[test]
fn branch_spec_new_uses_default_sizing() {
    let spec = ZedBranchSpec::new("ckpt-1", vec!["b1".to_string()]);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.validate().is_ok());
}

#[test]
fn branch_spec_validate_rejects_empty_ckpt() {
    let spec = ZedBranchSpec::new("  ", vec!["b1".to_string()]);
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("checkpoint"));
}

#[test]
fn branch_spec_validate_rejects_empty_branch_list() {
    let spec = ZedBranchSpec::new("ckpt-1", vec![]);
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("branch_ids"));
}

#[test]
fn branch_spec_validate_rejects_blank_branch_id() {
    let spec = ZedBranchSpec::new("ckpt-1", vec!["b1".to_string(), " ".to_string()]);
    let err = spec.validate().unwrap_err();
    assert!(err.to_string().contains("branch ids"));
}

#[test]
fn branch_spec_validate_rejects_zero_sizing() {
    let spec = ZedBranchSpec::new("ckpt-1", vec!["b1".to_string()]);
    assert!(
        ZedBranchSpec {
            vcpus: 0,
            ..spec.clone()
        }
        .validate()
        .is_err()
    );
    assert!(
        ZedBranchSpec {
            mem_mib: 0,
            ..spec
        }
        .validate()
        .is_err()
    );
}

#[test]
fn branch_outcome_fields() {
    let outcome = ZedBranchOutcome {
        branch_id: "b1".to_string(),
        sandbox_id: "sbx-b1".to_string(),
        ckpt_id: "ckpt-1".to_string(),
        workspace_id: "ws-1".to_string(),
    };
    assert_eq!(outcome.branch_id, "b1");
    assert_eq!(outcome.sandbox_id, "sbx-b1");
    assert_eq!(outcome.ckpt_id, "ckpt-1");
    assert_eq!(outcome.workspace_id, "ws-1");
}

// ---------------------------------------------------------------------------
// Shell quoting & command construction tests
// ---------------------------------------------------------------------------

#[test]
fn shell_quote_plain() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn shell_quote_special_chars_untouched() {
    assert_eq!(shell_quote("a b$;|&*"), "'a b$;|&*'");
}

#[test]
fn shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn env_export_basic() {
    assert_eq!(build_env_export("KEY", "value"), "export 'KEY'='value'");
}

#[test]
fn env_export_quotes_value() {
    assert_eq!(
        build_env_export("MSG", "a 'b' c"),
        r"export 'MSG'='a '\''b'\'' c'"
    );
}

#[test]
fn env_and_cwd_command_empty_inputs() {
    assert_eq!(build_env_and_cwd_command("true", None, &[]), "true");
}

#[test]
fn env_and_cwd_command_cwd_only() {
    assert_eq!(
        build_env_and_cwd_command("true", Some("/tmp"), &[]),
        "cd '/tmp' && true"
    );
}

#[test]
fn env_and_cwd_command_multiple_envs() {
    let out = build_env_and_cwd_command("run", None, &[("A", "1"), ("B", "2")]);
    assert_eq!(out, "export 'A'='1' && export 'B'='2' && run");
}

#[test]
fn command_with_timeout_no_cwd() {
    let out = build_command_with_timeout("sleep 10", None, Some(5));
    assert_eq!(out, "timeout 5 sh -c 'sleep 10'");
}

#[test]
fn command_with_timeout_and_cwd() {
    let out = build_command_with_timeout("ls", Some("/workspace"), Some(30));
    // shell_quote("cd '/workspace' && ls") wraps the inner single quotes.
    assert_eq!(out, r"timeout 30 sh -c 'cd '\''/workspace'\'' && ls'");
    // Verify semantic equivalence: the rendered line must contain both the
    // quoted cwd and the command, and start with the timeout prefix.
    assert!(out.starts_with("timeout 30 sh -c '"));
    assert!(out.ends_with("'"));
    assert!(out.contains("/workspace"));
    assert!(out.ends_with("ls'"));
}

#[test]
fn command_with_timeout_zero_is_ignored() {
    assert_eq!(build_command_with_timeout("ls", None, Some(0)), "ls");
}

#[test]
fn command_with_timeout_none_cwd_whitespace_ignored() {
    assert_eq!(build_command_with_timeout("ls", Some("  "), None), "ls");
}

#[test]
fn wrapped_command_has_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("$__rc"));
    assert!(wrapped.contains("(echo hi)"));
}

#[test]
fn write_file_script_has_base64_decode() {
    let script = build_write_file_script("/workspace/a.rs", "Zm9v");
    assert!(script.contains("base64 -d"));
    assert!(script.contains("Zm9v"));
    assert!(script.contains("mkdir -p"));
}

#[test]
fn read_file_script_has_base64_encode() {
    let script = build_read_file_script("/workspace/a.rs");
    assert!(script.starts_with("base64 "));
    assert!(script.contains("'/workspace/a.rs'"));
}

#[test]
fn mkdir_script_quotes_path() {
    assert_eq!(build_mkdir_script("/work space"), "mkdir -p '/work space'");
}

// ---------------------------------------------------------------------------
// Sentinel extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_exit_code_with_sentinel() {
    let raw = "hello\n__ZED_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert_eq!(clean, "hello\n");
}

#[test]
fn extract_exit_code_nonzero() {
    let (_, code) = extract_exit_code("boom\n__ZED_CVM_EXIT__:127\n");
    assert_eq!(code, 127);
}

#[test]
fn extract_exit_code_cmd_done_fallback() {
    let (_, code) = extract_exit_code("out\n__CMD_DONE__:3\n");
    assert_eq!(code, 3);
}

#[test]
fn extract_exit_code_sentinel_wins_over_cmd_done() {
    let (_, code) = extract_exit_code("__CMD_DONE__:3\n__ZED_CVM_EXIT__:9\n");
    assert_eq!(code, 9);
}

#[test]
fn extract_exit_code_no_sentinel_defaults_zero() {
    let (clean, code) = extract_exit_code("plain output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "plain output\n");
}

#[test]
fn extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "");
}

#[test]
fn extract_exit_code_malformed_sentinel_kept_in_stdout() {
    // A sentinel line whose payload does not parse as i32 is stripped from
    // stdout and the exit code falls back to UNKNOWN_EXIT_CODE.
    let (clean, code) = extract_exit_code("x\n__ZED_CVM_EXIT__:abc\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "x\n");
}

#[test]
fn is_timeout_exit_codes() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// Base64 I/O tests
// ---------------------------------------------------------------------------

#[test]
fn base64_roundtrip() {
    let data = b"fn main() { println!(\"hi\"); }";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, data);
}

#[test]
fn base64_empty() {
    let enc = encode_base64(b"");
    assert_eq!(enc, "");
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
}

#[test]
fn base64_lenient_strips_newlines() {
    let data = b"multi\nline\n";
    let enc = encode_base64(data);
    let with_ws = format!("{}\n{}", &enc[..enc.len() / 2], &enc[enc.len() / 2..]);
    assert_eq!(decode_base64_lenient(&with_ws).expect("decode"), data);
}

#[test]
fn base64_invalid_payload() {
    assert!(decode_base64_lenient("not!!base64@@").is_none());
}

#[test]
fn base64_binary_roundtrip() {
    let data: Vec<u8> = (0..=255u8).collect();
    let enc = encode_base64(&data);
    assert_eq!(decode_base64_lenient(&enc).expect("decode"), data);
}

// ---------------------------------------------------------------------------
// Config builder tests
// ---------------------------------------------------------------------------

#[test]
fn config_strips_trailing_slashes() {
    let c = ChronoVmConfig::new("https://example.com///", "k");
    assert_eq!(c.base_url, "https://example.com");
    assert_eq!(c.api_key, "k");
}

#[test]
fn config_defaults() {
    let c = ChronoVmConfig::new("https://example.com", "k");
    assert_eq!(c.template, DEFAULT_TEMPLATE);
    assert_eq!(c.vcpus, DEFAULT_VCPUS);
    assert_eq!(c.mem_mib, DEFAULT_MEM_MIB);
}

#[test]
fn config_builder_overrides() {
    let c = cfg()
        .with_template("t")
        .with_vcpus(8)
        .with_mem_mib(16384)
        .with_workspace_dir("/work");
    assert_eq!(c.template, "t");
    assert_eq!(c.vcpus, 8);
    assert_eq!(c.mem_mib, 16384);
    assert_eq!(c.workspace_dir, "/work");
}

#[test]
fn config_missing_api_key_from_env() {
    // The key may or may not be set in the environment; either way the
    // lookup helper must be well-defined.
    let _ = ChronoVmConfig::from_lookup("ZED_CVM_DEFINITELY_UNSET_VAR_XYZ");
    assert_eq!(ChronoVmConfig::from_lookup("ZED_CVM_DEFINITELY_UNSET_VAR_XYZ"), None);
}

#[test]
fn config_from_env_reports_missing_key() {
    // Clear-style behavior: when CHRONOVM_API_KEY is unset, from_env errors.
    match ChronoVmConfig::from_env() {
        Ok(_) => {
            // Key present in env: config must be valid.
            assert!(ChronoVmConfig::from_lookup(API_KEY_ENV).is_some());
        }
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::Invalid);
        }
    }
}

// ---------------------------------------------------------------------------
// Error mapping tests
// ---------------------------------------------------------------------------

#[test]
fn error_kind_classification() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(
        Error::Unavailable("x".into()).kind(),
        ErrorKind::Unavailable
    );
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::State("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
}

#[test]
fn error_kind_display() {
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
fn map_status_401_is_denied() {
    let e = map_status_error(reqwest::StatusCode::UNAUTHORIZED, "no", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn map_status_404_is_unavailable() {
    let e = map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn map_status_409_is_invalid() {
    let e = map_status_error(reqwest::StatusCode::CONFLICT, "dup", "create");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn map_status_429_503_unavailable() {
    assert_eq!(
        map_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "", "exec").kind(),
        ErrorKind::Unavailable
    );
    assert_eq!(
        map_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "", "exec").kind(),
        ErrorKind::Unavailable
    );
}

#[test]
fn map_status_500_is_failed() {
    let e = map_status_error(reqwest::StatusCode::INTERNAL_SERVER_ERROR, "boom", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("exec"));
}

#[test]
fn error_display_messages() {
    let e = Error::MissingApiKey;
    assert!(e.to_string().contains(API_KEY_ENV));
    assert!(e.to_string().contains("chronovm.com/edge/v1/agent/trial"));

    let e = Error::Http {
        operation: "exec",
        message: "boom".into(),
    };
    assert!(e.to_string().contains("exec"));
    assert!(e.to_string().contains("boom"));
}

// ---------------------------------------------------------------------------
// Checkpoint id extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_checkpoint_id_daemon_nested() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "ckpt-1"}});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-1"));
}

#[test]
fn extract_checkpoint_id_toplevel_keys() {
    let v = serde_json::json!({"checkpoint_id": "ckpt-2"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-2"));
    let v = serde_json::json!({"id": "ckpt-3"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-3"));
}

#[test]
fn extract_checkpoint_id_ignores_empty_and_missing() {
    let v = serde_json::json!({"daemon": {"ckpt_id": ""}, "id": "x"});
    // Empty daemon id falls through to top-level id.
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("x"));
    let v = serde_json::json!({});
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn extract_sandbox_id_from_response_shapes() {
    let v: serde_json::Value = serde_json::json!({"vm_id": "  vm-1  "});
    let r: zed_chronovm_agent::CreateSandboxResponse = serde_json::from_value(v).expect("parse");
    assert_eq!(r.extract_sandbox_id().as_deref(), Some("vm-1"));

    let v: serde_json::Value = serde_json::json!({"daemon": {"vm_id": "vm-2"}});
    let r: zed_chronovm_agent::CreateSandboxResponse = serde_json::from_value(v).expect("parse");
    assert_eq!(r.extract_sandbox_id().as_deref(), Some("vm-2"));

    let v: serde_json::Value = serde_json::json!({});
    let r: zed_chronovm_agent::CreateSandboxResponse = serde_json::from_value(v).expect("parse");
    assert!(r.extract_sandbox_id().is_none());
}

// ---------------------------------------------------------------------------
// ExecResponse normalization tests
// ---------------------------------------------------------------------------

#[test]
fn exec_outcome_success_flag() {
    let ok = ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(ok.is_success());
}

#[test]
fn exec_response_into_outcome_strips_sentinel() {
    let v: serde_json::Value = serde_json::json!({
        "stdout": "output\n__ZED_CVM_EXIT__:0\n",
        "exit_code": 0,
    });
    let resp: zed_chronovm_agent::ExecResponse = serde_json::from_value(v).expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "output\n");
}

#[test]
fn create_sandbox_request_serializes() {
    let req = CreateSandboxRequest {
        template: "coding-agent".into(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let v = serde_json::to_value(&req).expect("serialize");
    assert_eq!(v["template"], "coding-agent");
    assert_eq!(v["vcpus"], 2);
    assert_eq!(v["mem_mib"], 2048);
}

// ---------------------------------------------------------------------------
// Serde roundtrip tests
// ---------------------------------------------------------------------------

#[test]
fn workspace_spec_serde_roundtrip() {
    let spec = sample_spec();
    let json = serde_json::to_string(&spec).expect("serialize");
    let back: ZedWorkspaceSpec = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, spec);
}

#[test]
fn agent_command_serde_roundtrip() {
    let cmd = ZedAgentCommand::new("cargo test")
        .with_cwd("/workspace")
        .with_env("X", "1")
        .with_timeout(60);
    let json = serde_json::to_string(&cmd).expect("serialize");
    let back: ZedAgentCommand = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, cmd);
}

#[test]
fn tool_result_serde_roundtrip() {
    let r = ZedToolResult {
        workspace_id: "ws-1".into(),
        sandbox_id: "sbx-1".into(),
        exit_code: 0,
        stdout: "ok\n".into(),
        stderr: String::new(),
    };
    let json = serde_json::to_string(&r).expect("serialize");
    let back: ZedToolResult = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, r);
}

#[test]
fn workspace_serde_roundtrip() {
    let ws = sample_workspace();
    let json = serde_json::to_string(&ws).expect("serialize");
    let back: ZedWorkspace = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, ws);
}

#[test]
fn branch_spec_serde_roundtrip() {
    let spec = ZedBranchSpec::new("ckpt-1", vec!["b1".into(), "b2".into()]);
    let json = serde_json::to_string(&spec).expect("serialize");
    let back: ZedBranchSpec = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, spec);
}

#[test]
fn branch_outcome_serde_roundtrip() {
    let o = ZedBranchOutcome {
        branch_id: "b1".into(),
        sandbox_id: "sbx-b1".into(),
        ckpt_id: "ckpt-1".into(),
        workspace_id: "ws-1".into(),
    };
    let json = serde_json::to_string(&o).expect("serialize");
    let back: ZedBranchOutcome = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, o);
}

#[test]
fn workspace_reason_serde_snake_case() {
    let s = serde_json::to_string(&ZedWorkspaceReason::DurableRemoteSession).expect("serialize");
    assert_eq!(s, "\"durable_remote_session\"");
    let back: ZedWorkspaceReason = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(back, ZedWorkspaceReason::DurableRemoteSession);
}

// ---------------------------------------------------------------------------
// Offline engine / backend registry tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn engine_register_and_resolve() {
    let e = engine();
    assert_eq!(e.resolve_sandbox_id("ws-1").await, "ws-1");
    e.register_sandbox("ws-1", "sbx-1".to_string()).await;
    assert_eq!(e.resolve_sandbox_id("ws-1").await, "sbx-1");
    assert_eq!(e.tracked_sandbox_count().await, 1);
    assert_eq!(e.tracked_sandbox_names().await, vec!["ws-1".to_string()]);
}

#[tokio::test]
async fn engine_unregister_take() {
    let e = engine();
    e.register_sandbox("ws-1", "sbx-1".to_string()).await;
    let taken = e.unregister_take_sandbox("ws-1").await;
    assert_eq!(taken.as_deref(), Some("sbx-1"));
    assert_eq!(e.tracked_sandbox_count().await, 0);
    // Unknown take is None.
    assert!(e.unregister_take_sandbox("nope").await.is_none());
}

#[tokio::test]
async fn engine_clone_for_parallel_is_isolated() {
    let e = engine();
    e.register_sandbox("ws-1", "sbx-1".to_string()).await;
    let clone = e.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("b1", "sbx-b1".to_string()).await;
    assert_eq!(clone.tracked_sandbox_count().await, 1);
    // Parent registry untouched.
    assert_eq!(e.tracked_sandbox_count().await, 1);
    assert_eq!(e.resolve_sandbox_id("b1").await, "b1");
}

#[tokio::test]
async fn engine_destroy_unknown_registered_name_is_ok() {
    let e = engine();
    // No registration: destroy_registered_sandbox is a no-op success.
    e.destroy_registered_sandbox("never-existed").await.expect("ok");
}

#[tokio::test]
async fn engine_destroy_all_empty_is_ok() {
    let e = engine();
    e.destroy_all_sandboxes().await.expect("ok");
    assert_eq!(e.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn engine_config_accessor() {
    let e = engine();
    assert_eq!(e.config().base_url, "https://example.com");
    assert_eq!(e.config().api_key, "k");
}

#[tokio::test]
async fn engine_from_api_key_uses_default_url() {
    let e = ChronoVmEngine::from_api_key("cvm_trk_x").expect("engine");
    assert_eq!(e.config().base_url, DEFAULT_BASE_URL);
    assert_eq!(e.config().api_key, "cvm_trk_x");
}

#[tokio::test]
async fn backend_starts_empty() {
    let b = backend();
    assert_eq!(b.tracked_workspace_count().await, 0);
    assert!(b.get_workspace("ws-1").await.is_none());
}

#[tokio::test]
async fn backend_close_unknown_workspace_is_ok() {
    let b = backend();
    b.close_workspace("never-opened").await.expect("idempotent");
}

#[tokio::test]
async fn backend_close_all_empty_is_ok() {
    let b = backend();
    b.close_all().await.expect("ok");
    assert_eq!(b.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn backend_unknown_workspace_run_command_is_state_error() {
    let b = backend();
    let err = b
        .run_terminal_command("ws-nope", &ZedAgentCommand::new("ls"))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown workspace"));
}

#[tokio::test]
async fn backend_empty_workspace_id_rejected() {
    let b = backend();
    let err = b
        .run_terminal_command("  ", &ZedAgentCommand::new("ls"))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);

    let err = b.sync_buffer("", "/workspace/a.rs", b"x").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);

    let err = b.read_buffer(" ", "/workspace/a.rs").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn backend_empty_guest_path_rejected() {
    let b = backend();
    let err = b.sync_buffer("ws-1", "  ", b"x").await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn backend_fork_validation_before_network() {
    let b = backend();
    // Empty branch list fails validation even before any HTTP call.
    let err = b
        .fork_speculative_branches("ws-1", &ZedBranchSpec::new("ckpt-1", vec![]))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn backend_fork_unknown_workspace_is_state_error() {
    let b = backend();
    let err = b
        .fork_speculative_branches(
            "ws-nope",
            &ZedBranchSpec::new("ckpt-1", vec!["b1".to_string()]),
        )
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown workspace"));
}

#[tokio::test]
async fn backend_arc_construction() {
    let b = ChronoVmZedBackend::arc(engine());
    assert_eq!(b.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn backend_from_api_key() {
    let b = ChronoVmZedBackend::from_api_key("cvm_trk_x").expect("backend");
    assert_eq!(b.engine().config().base_url, DEFAULT_BASE_URL);
}

#[tokio::test]
async fn backend_branch_registration_on_parent_engine() {
    // Simulates the fork registration contract: after forking a branch on an
    // isolated engine clone, the parent engine must resolve the branch id.
    let b = backend();
    let clone = b.engine().clone_for_parallel();
    clone.register_sandbox("b1", "sbx-b1".to_string()).await;
    b.engine().register_sandbox("b1", "sbx-b1".to_string()).await;
    assert_eq!(b.engine().resolve_sandbox_id("b1").await, "sbx-b1");
    // The clone's registry stays independent.
    assert_eq!(clone.tracked_sandbox_count().await, 1);
    assert_eq!(b.engine().tracked_sandbox_count().await, 1);
}

#[test]
fn backend_trait_is_object_safe() {
    use std::sync::Arc;

    // ChronoVmZedBackend implements the trait; confirm the trait is usable
    // as a trait object via Arc.
    let boxed: Arc<dyn ZedAgentBackend> = Arc::new(ChronoVmZedBackend::new(engine()));
    assert_eq!(boxed.backend_name(), "chronovm-zed-backend");
}

#[tokio::test]
async fn transport_error_mapping_non_connect() {
    // exec against a closed local port exercises the transport-error path
    // and map_transport_error mapping.
    let c = ChronoVmConfig::new("http://127.0.0.1:1/", "k");
    let e = ChronoVmEngine::new(c).expect("engine");
    let err = e.exec_raw("sbx-1", "true").await.unwrap_err();
    assert!(matches!(err.kind(), ErrorKind::Unavailable | ErrorKind::Failed));
    assert!(err.to_string().contains("ChronoVM"));
}