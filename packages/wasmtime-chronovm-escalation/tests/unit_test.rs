use wasmtime_chronovm_escalation::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    shell_quote, ChronoVmConfig, ChronoVmEngine, ChronoVmWasmtimeBridge, CreateSandboxRequest,
    DaemonExec, Error, ErrorKind, EscalationSizing, ExecOutcome, ExecResponse, ForkRequest,
    ProvisionRequest, WasiCapabilityRequest, WasiEscalationPolicy, WasiEscalationReason,
    WasiRouteDecision, WasiRouteTarget, WasmtimeBridge, WasmtimeSession, WasmtimeStepRequest,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn bridge() -> ChronoVmWasmtimeBridge {
    ChronoVmWasmtimeBridge::new(engine())
}

fn sample_request() -> WasiCapabilityRequest {
    WasiCapabilityRequest {
        needs_full_syscalls: false,
        needs_native_toolchain: true,
        needs_outbound_network: false,
        needs_browser: false,
        requested_vcpus: 4,
        requested_mem_mib: 2048,
    }
}

fn sample_session() -> WasmtimeSession {
    WasmtimeSession {
        session_id: "sess-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        escalation_reason: WasiEscalationReason::NativeToolchainRequired,
        sleeping: false,
    }
}

// ---------------------------------------------------------------------------
// WasiRouteTarget tests
// ---------------------------------------------------------------------------

#[test]
fn route_target_is_kvm_variants() {
    assert!(WasiRouteTarget::EscalateToChronoVmKvm.is_kvm());
    assert!(!WasiRouteTarget::RunInWasmtimeWasi.is_kvm());
}

#[test]
fn route_target_as_str_covers_all_variants() {
    assert_eq!(
        WasiRouteTarget::RunInWasmtimeWasi.as_str(),
        "run_in_wasmtime_wasi"
    );
    assert_eq!(
        WasiRouteTarget::EscalateToChronoVmKvm.as_str(),
        "escalate_to_chronovm_kvm"
    );
}

#[test]
fn route_target_serde_roundtrip() {
    let target = WasiRouteTarget::EscalateToChronoVmKvm;
    let json = serde_json::to_string(&target).expect("json");
    let parsed: WasiRouteTarget = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, target);
}

// ---------------------------------------------------------------------------
// WasiEscalationReason tests
// ---------------------------------------------------------------------------

#[test]
fn escalation_reason_as_str_covers_all_variants() {
    assert_eq!(
        WasiEscalationReason::FullSyscallsRequired.as_str(),
        "full_syscalls_required"
    );
    assert_eq!(
        WasiEscalationReason::NativeToolchainRequired.as_str(),
        "native_toolchain_required"
    );
    assert_eq!(
        WasiEscalationReason::NestedBuildRequired.as_str(),
        "nested_build_required"
    );
    assert_eq!(
        WasiEscalationReason::BrowserAutomationRequired.as_str(),
        "browser_automation_required"
    );
    assert_eq!(
        WasiEscalationReason::OutboundNetworkRequired.as_str(),
        "outbound_network_required"
    );
    assert_eq!(
        WasiEscalationReason::VcpuBudgetExceeded.as_str(),
        "vcpu_budget_exceeded"
    );
    assert_eq!(
        WasiEscalationReason::MemoryBudgetExceeded.as_str(),
        "memory_budget_exceeded"
    );
    assert_eq!(
        WasiEscalationReason::ExplicitPolicyOverride.as_str(),
        "explicit_policy_override"
    );
}

#[test]
fn escalation_reason_serde_roundtrip() {
    let reason = WasiEscalationReason::BrowserAutomationRequired;
    let json = serde_json::to_string(&reason).expect("json");
    let parsed: WasiEscalationReason = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, reason);
}

// ---------------------------------------------------------------------------
// WasiCapabilityRequest tests
// ---------------------------------------------------------------------------

#[test]
fn capability_request_wasm_only_has_no_hard_demand() {
    let req = WasiCapabilityRequest::wasm_only();
    assert!(!req.needs_full_syscalls);
    assert!(!req.needs_native_toolchain);
    assert!(!req.needs_outbound_network);
    assert!(!req.needs_browser);
    assert!(!req.has_hard_demand());
    assert_eq!(req.requested_vcpus, 1);
    assert_eq!(req.requested_mem_mib, 512);
}

#[test]
fn capability_request_has_hard_demand_each_flag() {
    let base = WasiCapabilityRequest::wasm_only();
    assert!(
        WasiCapabilityRequest {
            needs_full_syscalls: true,
            ..base.clone()
        }
        .has_hard_demand()
    );
    assert!(
        WasiCapabilityRequest {
            needs_native_toolchain: true,
            ..base.clone()
        }
        .has_hard_demand()
    );
    assert!(
        WasiCapabilityRequest {
            needs_outbound_network: true,
            ..base.clone()
        }
        .has_hard_demand()
    );
    assert!(
        WasiCapabilityRequest {
            needs_browser: true,
            ..base
        }
        .has_hard_demand()
    );
}

#[test]
fn capability_request_serde_roundtrip() {
    let req = sample_request();
    let json = serde_json::to_string(&req).expect("json");
    let parsed: WasiCapabilityRequest = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, req);
}

// ---------------------------------------------------------------------------
// WasiEscalationPolicy tests
// ---------------------------------------------------------------------------

#[test]
fn policy_default_values() {
    let p = WasiEscalationPolicy::default();
    assert!(p.escalate_full_syscalls);
    assert!(p.escalate_native_toolchain);
    assert!(p.escalate_browser);
    assert!(p.escalate_outbound_network);
    assert_eq!(p.max_local_vcpus, 2);
    assert_eq!(p.max_local_mem_mib, 4096);
    assert!(!p.always_escalate);
}

#[test]
fn policy_never_escalate() {
    let p = WasiEscalationPolicy::never_escalate();
    let decision = p.decide(&sample_request());
    assert_eq!(decision.target, WasiRouteTarget::RunInWasmtimeWasi);
    assert!(decision.reason.is_none());
}

#[test]
fn policy_always_escalate_constructor() {
    let p = WasiEscalationPolicy::always_escalate();
    assert!(p.always_escalate);
    let decision = p.decide(&WasiCapabilityRequest::wasm_only());
    assert_eq!(
        decision.reason,
        Some(WasiEscalationReason::ExplicitPolicyOverride)
    );
}

#[test]
fn policy_serde_roundtrip() {
    let p = WasiEscalationPolicy::default();
    let json = serde_json::to_string(&p).expect("json");
    let parsed: WasiEscalationPolicy = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, p);
}

// ---------------------------------------------------------------------------
// WasiEscalationPolicy::decide routing tests
// ---------------------------------------------------------------------------

#[test]
fn policy_decide_wasm_only_stays_local() {
    let p = WasiEscalationPolicy::default();
    let decision = p.decide(&WasiCapabilityRequest::wasm_only());
    assert_eq!(decision.target, WasiRouteTarget::RunInWasmtimeWasi);
    assert!(!decision.should_escalate());
    assert!(decision.reason.is_none());
}

#[test]
fn policy_decide_always_escalate_wins() {
    let p = WasiEscalationPolicy::always_escalate();
    let decision = p.decide(&WasiCapabilityRequest::wasm_only());
    assert!(decision.should_escalate());
    assert_eq!(
        decision.reason,
        Some(WasiEscalationReason::ExplicitPolicyOverride)
    );
}

#[test]
fn policy_decide_native_toolchain_priority() {
    let p = WasiEscalationPolicy::default();
    let req = WasiCapabilityRequest {
        needs_native_toolchain: true,
        needs_browser: true,
        needs_full_syscalls: true,
        needs_outbound_network: true,
        requested_vcpus: 8,
        requested_mem_mib: 8192,
    };
    let decision = p.decide(&req);
    assert_eq!(
        decision.reason,
        Some(WasiEscalationReason::NativeToolchainRequired)
    );
}

#[test]
fn policy_decide_browser_over_syscalls() {
    let p = WasiEscalationPolicy::default();
    let req = WasiCapabilityRequest {
        needs_full_syscalls: true,
        needs_browser: true,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision = p.decide(&req);
    assert_eq!(
        decision.reason,
        Some(WasiEscalationReason::BrowserAutomationRequired)
    );
}

#[test]
fn policy_decide_syscalls_over_network() {
    let p = WasiEscalationPolicy::default();
    let req = WasiCapabilityRequest {
        needs_full_syscalls: true,
        needs_outbound_network: true,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision = p.decide(&req);
    assert_eq!(decision.reason, Some(WasiEscalationReason::FullSyscallsRequired));
}

#[test]
fn policy_decide_network_escalates() {
    let p = WasiEscalationPolicy::default();
    let req = WasiCapabilityRequest {
        needs_outbound_network: true,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision = p.decide(&req);
    assert_eq!(
        decision.reason,
        Some(WasiEscalationReason::OutboundNetworkRequired)
    );
}

#[test]
fn policy_decide_vcpu_budget_exceeded() {
    let p = WasiEscalationPolicy::default();
    let req = WasiCapabilityRequest {
        requested_vcpus: 4,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision = p.decide(&req);
    assert_eq!(decision.reason, Some(WasiEscalationReason::VcpuBudgetExceeded));
}

#[test]
fn policy_decide_mem_budget_exceeded() {
    let p = WasiEscalationPolicy::default();
    let req = WasiCapabilityRequest {
        requested_mem_mib: 8192,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision = p.decide(&req);
    assert_eq!(
        decision.reason,
        Some(WasiEscalationReason::MemoryBudgetExceeded)
    );
}

#[test]
fn policy_decide_disabled_flag_keeps_local() {
    let p = WasiEscalationPolicy {
        escalate_full_syscalls: false,
        escalate_native_toolchain: false,
        escalate_browser: false,
        escalate_outbound_network: false,
        ..WasiEscalationPolicy::default()
    };
    let req = WasiCapabilityRequest {
        needs_full_syscalls: true,
        needs_native_toolchain: true,
        needs_browser: true,
        needs_outbound_network: true,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision = p.decide(&req);
    assert_eq!(decision.target, WasiRouteTarget::RunInWasmtimeWasi);
}

#[test]
fn policy_decide_zero_budget_disables_check() {
    let p = WasiEscalationPolicy {
        max_local_vcpus: 0,
        max_local_mem_mib: 0,
        ..WasiEscalationPolicy::default()
    };
    let req = WasiCapabilityRequest {
        requested_vcpus: 64,
        requested_mem_mib: 65536,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision = p.decide(&req);
    assert_eq!(decision.target, WasiRouteTarget::RunInWasmtimeWasi);
}

#[test]
fn policy_decide_sizing_clamps_minimums() {
    let p = WasiEscalationPolicy::default();
    let req = WasiCapabilityRequest {
        needs_native_toolchain: true,
        requested_vcpus: 0,
        requested_mem_mib: 0,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision: WasiRouteDecision = p.decide(&req);
    assert!(decision.vcpus >= 1);
    assert!(decision.mem_mib >= 512);
}

#[test]
fn policy_decide_passes_through_sizing() {
    let p = WasiEscalationPolicy::default();
    let req = WasiCapabilityRequest {
        needs_full_syscalls: true,
        requested_vcpus: 8,
        requested_mem_mib: 16384,
        ..WasiCapabilityRequest::wasm_only()
    };
    let decision = p.decide(&req);
    assert_eq!(decision.vcpus, 8);
    assert_eq!(decision.mem_mib, 16384);
}

#[test]
fn route_decision_serde_roundtrip() {
    let decision = WasiEscalationPolicy::default().decide(&sample_request());
    let json = serde_json::to_string(&decision).expect("json");
    let parsed: WasiRouteDecision = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, decision);
}

// ---------------------------------------------------------------------------
// EscalationSizing tests
// ---------------------------------------------------------------------------

#[test]
fn sizing_default_values() {
    let s = EscalationSizing::default();
    assert_eq!(s.vcpus, DEFAULT_VCPUS);
    assert_eq!(s.mem_mib, DEFAULT_MEM_MIB);
    assert!(s.validate().is_ok());
}

#[test]
fn sizing_from_request_clamps() {
    let req = WasiCapabilityRequest {
        requested_vcpus: 0,
        requested_mem_mib: 1,
        ..WasiCapabilityRequest::wasm_only()
    };
    let s = EscalationSizing::from_request(&req);
    assert_eq!(s.vcpus, 1);
    assert_eq!(s.mem_mib, 512);
}

#[test]
fn sizing_from_request_passes_through() {
    let req = WasiCapabilityRequest {
        requested_vcpus: 4,
        requested_mem_mib: 4096,
        ..WasiCapabilityRequest::wasm_only()
    };
    let s = EscalationSizing::from_request(&req);
    assert_eq!(s.vcpus, 4);
    assert_eq!(s.mem_mib, 4096);
}

#[test]
fn sizing_rejects_zero_vcpus() {
    let s = EscalationSizing {
        vcpus: 0,
        mem_mib: 2048,
    };
    assert!(matches!(s.validate(), Err(Error::Invalid(_))));
}

#[test]
fn sizing_rejects_zero_mem() {
    let s = EscalationSizing {
        vcpus: 2,
        mem_mib: 0,
    };
    assert!(matches!(s.validate(), Err(Error::Invalid(_))));
}

#[test]
fn sizing_serde_roundtrip() {
    let s = EscalationSizing::default();
    let json = serde_json::to_string(&s).expect("json");
    let parsed: EscalationSizing = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, s);
}

// ---------------------------------------------------------------------------
// ProvisionRequest tests
// ---------------------------------------------------------------------------

#[test]
fn provision_request_new_uses_defaults() {
    let req = ProvisionRequest::new("sess", WasiEscalationReason::FullSyscallsRequired);
    assert_eq!(req.session_id, "sess");
    assert_eq!(req.template, DEFAULT_TEMPLATE);
    assert_eq!(req.sizing.vcpus, DEFAULT_VCPUS);
    assert_eq!(req.sizing.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(
        req.escalation_reason,
        WasiEscalationReason::FullSyscallsRequired
    );
}

#[test]
fn provision_request_validation_success() {
    let req = ProvisionRequest::new("sess", WasiEscalationReason::FullSyscallsRequired);
    assert!(req.validate().is_ok());
}

#[test]
fn provision_request_rejects_blank_session_id() {
    let req = ProvisionRequest {
        session_id: "   ".to_string(),
        ..ProvisionRequest::new("sess", WasiEscalationReason::FullSyscallsRequired)
    };
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn provision_request_rejects_blank_template() {
    let req = ProvisionRequest {
        template: String::new(),
        ..ProvisionRequest::new("sess", WasiEscalationReason::FullSyscallsRequired)
    };
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn provision_request_rejects_bad_sizing() {
    let req = ProvisionRequest {
        sizing: EscalationSizing {
            vcpus: 0,
            mem_mib: 2048,
        },
        ..ProvisionRequest::new("sess", WasiEscalationReason::FullSyscallsRequired)
    };
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn provision_request_serde_roundtrip() {
    let req = ProvisionRequest::new("sess", WasiEscalationReason::NativeToolchainRequired);
    let json = serde_json::to_string(&req).expect("json");
    let parsed: ProvisionRequest = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, req);
}

// ---------------------------------------------------------------------------
// WasmtimeStepRequest tests
// ---------------------------------------------------------------------------

#[test]
fn step_request_builders() {
    let req = WasmtimeStepRequest::new("sess", "cargo build")
        .with_cwd("/workspace")
        .with_env("RUSTFLAGS", "-C target-cpu=native")
        .with_timeout(120);
    assert_eq!(req.session_id, "sess");
    assert_eq!(req.command, "cargo build");
    assert_eq!(req.cwd.as_deref(), Some("/workspace"));
    assert_eq!(
        req.env_vars,
        vec![("RUSTFLAGS".to_string(), "-C target-cpu=native".to_string())]
    );
    assert_eq!(req.timeout_secs, Some(120));
}

#[test]
fn step_request_validation_success() {
    let req = WasmtimeStepRequest::new("sess", "echo hi");
    assert!(req.validate().is_ok());
}

#[test]
fn step_request_rejects_blank_session_id() {
    let req = WasmtimeStepRequest::new("  ", "echo hi");
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn step_request_rejects_blank_command() {
    let req = WasmtimeStepRequest::new("sess", "   ");
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn step_request_serde_roundtrip() {
    let req = WasmtimeStepRequest::new("sess", "make test").with_env("CI", "1");
    let json = serde_json::to_string(&req).expect("json");
    let parsed: WasmtimeStepRequest = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, req);
}

// ---------------------------------------------------------------------------
// ForkRequest tests
// ---------------------------------------------------------------------------

#[test]
fn fork_request_validation_success() {
    let req = ForkRequest {
        ckpt_id: "ckpt-1".to_string(),
        session_ids: vec!["fork-a".to_string(), "fork-b".to_string()],
        sizing: EscalationSizing::default(),
    };
    assert!(req.validate().is_ok());
}

#[test]
fn fork_request_rejects_blank_ckpt() {
    let req = ForkRequest {
        ckpt_id: " ".to_string(),
        session_ids: vec!["fork-a".to_string()],
        sizing: EscalationSizing::default(),
    };
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn fork_request_rejects_empty_list() {
    let req = ForkRequest {
        ckpt_id: "ckpt-1".to_string(),
        session_ids: vec![],
        sizing: EscalationSizing::default(),
    };
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

#[test]
fn fork_request_rejects_blank_session_id() {
    let req = ForkRequest {
        ckpt_id: "ckpt-1".to_string(),
        session_ids: vec!["ok".to_string(), " ".to_string()],
        sizing: EscalationSizing::default(),
    };
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
}

// ---------------------------------------------------------------------------
// WasmtimeSession / WasmtimeStepResult tests
// ---------------------------------------------------------------------------

#[test]
fn session_is_ready_when_awake() {
    let sess = sample_session();
    assert!(sess.is_ready());
    assert!(!sess.sleeping);
}

#[test]
fn session_is_not_ready_when_sleeping() {
    let sess = WasmtimeSession {
        sleeping: true,
        ..sample_session()
    };
    assert!(!sess.is_ready());
}

#[test]
fn session_serde_roundtrip() {
    let sess = sample_session();
    let json = serde_json::to_string(&sess).expect("json");
    let parsed: WasmtimeSession = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, sess);
}

#[test]
fn step_result_success_helper() {
    let res = wasmtime_chronovm_escalation::WasmtimeStepResult {
        session_id: "s".to_string(),
        sandbox_id: "sbx".to_string(),
        escalation_reason: WasiEscalationReason::FullSyscallsRequired,
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
    };
    assert!(res.is_success());
    let failed = wasmtime_chronovm_escalation::WasmtimeStepResult {
        exit_code: 1,
        ..res
    };
    assert!(!failed.is_success());
}

#[test]
fn step_result_serde_roundtrip() {
    let res = wasmtime_chronovm_escalation::WasmtimeStepResult {
        session_id: "s".to_string(),
        sandbox_id: "sbx".to_string(),
        escalation_reason: WasiEscalationReason::BrowserAutomationRequired,
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    };
    let json = serde_json::to_string(&res).expect("json");
    let parsed: wasmtime_chronovm_escalation::WasmtimeStepResult =
        serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, res);
}

// ---------------------------------------------------------------------------
// Config tests
// ---------------------------------------------------------------------------

#[test]
fn config_normalizes_base_url() {
    assert_eq!(cfg().base_url, "https://example.com");
}

#[test]
fn config_builders_override_defaults() {
    let cfg = ChronoVmConfig::new(DEFAULT_BASE_URL, "k")
        .with_template("custom-template")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/work");
    assert_eq!(cfg.template, "custom-template");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workspace_dir, "/work");
}

#[test]
fn config_from_lookup_filters_empty_values() {
    assert_eq!(ChronoVmConfig::from_lookup("WASMTIME_TEST_MISSING_KEY"), None);
}

#[test]
fn config_from_env_requires_api_key() {
    std::env::remove_var("CHRONOVM_API_KEY");
    assert!(matches!(
        ChronoVmConfig::from_env(),
        Err(Error::MissingApiKey)
    ));
}

// ---------------------------------------------------------------------------
// Shell quoting + env wrapping tests
// ---------------------------------------------------------------------------

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    assert_eq!(shell_quote("hello"), "'hello'");
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn build_env_export_wraps_posix_export() {
    assert_eq!(build_env_export("RUST_LOG", "info"), "export 'RUST_LOG'='info'");
    assert_eq!(build_env_export("MSG", "it's"), r"export 'MSG'='it'\''s'");
}

#[test]
fn build_env_and_cwd_command_full_form() {
    let cmd = build_env_and_cwd_command(
        "cargo build",
        Some("/workspace"),
        &[("RUSTFLAGS", "-C target-cpu=native")],
    );
    assert_eq!(
        cmd,
        "cd '/workspace' && export 'RUSTFLAGS'='-C target-cpu=native' && cargo build"
    );
}

#[test]
fn build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("make test", None, &[("CI", "1")]);
    assert_eq!(cmd, "export 'CI'='1' && make test");
}

#[test]
fn build_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("pwd", Some("/tmp"), &[]);
    assert_eq!(cmd, "cd '/tmp' && pwd");
}

#[test]
fn build_env_and_cwd_command_ignores_blank_cwd_and_empty_env() {
    assert_eq!(build_env_and_cwd_command("pwd", Some("  "), &[]), "pwd");
    assert_eq!(build_env_and_cwd_command("pwd", None, &[]), "pwd");
}

#[test]
fn build_command_with_timeout_cd_wraps_timeout() {
    let cmd = build_command_with_timeout("pwd", Some("/tmp"), Some(10));
    assert!(cmd.starts_with("timeout 10 sh -c '"));
    assert!(cmd.contains("cd"));
    assert!(cmd.contains("/tmp"));
    assert!(cmd.contains("pwd"));
}

#[test]
fn build_command_with_timeout_ignores_blank_cwd_and_zero_timeout() {
    assert_eq!(build_command_with_timeout("pwd", Some("  "), None), "pwd");
    assert_eq!(build_command_with_timeout("pwd", None, Some(0)), "pwd");
}

#[test]
fn build_wrapped_command_uses_wasmtime_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains(r#"printf '\n__WASMTIME_CVM_EXIT__:%s\n' "$__rc""#));
}

#[test]
fn build_file_scripts_quote_paths() {
    let write = build_write_file_script("/tmp/a b", "aGVsbG8=");
    assert!(write.contains("mkdir -p \"$(dirname '/tmp/a b')\""));
    assert!(write.contains("base64 -d > '/tmp/a b'"));
    assert_eq!(build_read_file_script("/tmp/a b"), "base64 '/tmp/a b'");
    assert_eq!(build_mkdir_script("/tmp/a b"), "mkdir -p '/tmp/a b'");
}

// ---------------------------------------------------------------------------
// Sentinel extraction tests
// ---------------------------------------------------------------------------

#[test]
fn extract_exit_code_prefers_wasmtime_sentinel_and_strips_lines() {
    let raw = format!("before\n{EXIT_SENTINEL_PREFIX}7\n__CMD_DONE__:3\nafter");
    let (clean, code) = extract_exit_code(&raw);
    assert_eq!(code, 7);
    assert_eq!(clean, "before\nafter\n");
}

#[test]
fn extract_exit_code_defaults_to_zero_when_absent() {
    let (clean, code) = extract_exit_code("hello\nworld");
    assert_eq!(code, 0);
    assert_eq!(clean, "hello\nworld\n");
}

#[test]
fn extract_exit_code_ignores_malformed_codes() {
    let (clean, code) = extract_exit_code("ok\n__WASMTIME_CVM_EXIT__:nope");
    assert_eq!(code, 0);
    assert_eq!(clean, "ok\n");
}

// ---------------------------------------------------------------------------
// Base64 tests
// ---------------------------------------------------------------------------

#[test]
fn base64_roundtrip_and_lenient_decode() {
    let bytes = b"hello wasmtime\n";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
    assert_eq!(decode_base64_lenient(" aGVsbG8=").as_deref(), Some(b"hello".as_slice()));
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
}

#[test]
fn base64_decode_rejects_garbage() {
    assert_eq!(decode_base64_lenient("not base64!!"), None);
}

// ---------------------------------------------------------------------------
// ExecOutcome / ExecResponse tests
// ---------------------------------------------------------------------------

#[test]
fn exec_outcome_success_helper() {
    assert!(ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    }
    .is_success());
    assert!(!ExecOutcome {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 1,
    }
    .is_success());
}

#[test]
fn daemon_exec_prefers_clean_stdout() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"daemon":{"clean_stdout":"clean","stdout":"raw","stderr":"bad","exit_code":9}}"#,
    )
    .expect("parse");
    assert_eq!(resp.raw_stdout(), "clean");
    assert_eq!(resp.raw_stderr(), "bad");
    assert_eq!(resp.daemon_exit_code(), 9);
}

#[test]
fn daemon_exec_falls_back_to_top_level() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"stdout":"out","stderr":"err","exit_code":4}"#).expect("parse");
    assert_eq!(resp.raw_stdout(), "out");
    assert_eq!(resp.raw_stderr(), "err");
    assert_eq!(resp.daemon_exit_code(), 4);
}

#[test]
fn exec_response_into_outcome_uses_sentinel() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"daemon":{"clean_stdout":"hello\n__WASMTIME_CVM_EXIT__:12\n","stderr":"warn"}}"#,
    )
    .expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 12);
    assert_eq!(out.stdout, "hello\n");
    assert_eq!(out.stderr, "warn");
}

#[test]
fn create_sandbox_request_shape() {
    let v = serde_json::to_value(CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    })
    .expect("json");
    assert_eq!(v["template"], "coding-agent");
    assert_eq!(v["vcpus"], 2);
    assert_eq!(v["mem_mib"], 2048);
    assert!(v.get("vcpu").is_none());
    assert!(v.get("memory_mb").is_none());
}

#[test]
fn daemon_exec_struct_parses_nested_fields() {
    let d: DaemonExec = serde_json::from_str(
        r#"{"clean_stdout":"c","stdout":"s","stderr":"e","exit_code":3}"#,
    )
    .expect("parse");
    assert_eq!(d.clean_stdout.as_deref(), Some("c"));
    assert_eq!(d.stdout.as_deref(), Some("s"));
    assert_eq!(d.stderr.as_deref(), Some("e"));
    assert_eq!(d.exit_code, Some(3));
}

// ---------------------------------------------------------------------------
// Error mapping tests
// ---------------------------------------------------------------------------

#[test]
fn extract_checkpoint_id_prefers_daemon() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"daemon":{"ckpt_id":"ckpt-daemon"},"ckpt_id":"ckpt-top"}"#)
            .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-daemon"));
}

#[test]
fn extract_checkpoint_id_falls_back_to_top_level_aliases() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id":"ckpt-alias"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-alias"));
}

#[test]
fn extract_checkpoint_id_missing_returns_none() {
    let v: serde_json::Value = serde_json::json!({});
    assert_eq!(extract_checkpoint_id(&v), None);
}

#[test]
fn map_status_error_maps_taxonomy() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(401).expect("status"), "x", "op"),
        Error::Denied(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(404).expect("status"), "x", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(409).expect("status"), "x", "op"),
        Error::Invalid(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(429).expect("status"), "x", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(500).expect("status"), "x", "op"),
        Error::Http { .. }
    ));
}

#[test]
fn is_timeout_exit_covers_timeout_codes() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

#[test]
fn error_kind_classification_and_display() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Unsupported("x".into()).kind(), ErrorKind::Unsupported);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Unsupported.to_string(), "unsupported");
}

// ---------------------------------------------------------------------------
// Engine + bridge offline tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn engine_tracks_registered_names_offline() {
    let engine = engine();
    engine.register_sandbox("session-a", "sbx-a".to_string()).await;
    engine.register_sandbox("session-b", "sbx-b".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(
        engine.tracked_sandbox_names().await,
        vec!["session-a".to_string(), "session-b".to_string()]
    );
}

#[tokio::test]
async fn engine_resolve_falls_back_to_name() {
    let engine = engine();
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
}

#[tokio::test]
async fn engine_clone_for_parallel_has_isolated_registry() {
    let engine = engine();
    engine.register_sandbox("parent", "sbx-p".to_string()).await;
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("child", "sbx-c".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(clone.tracked_sandbox_count().await, 1);
}

#[tokio::test]
async fn bridge_provision_validation_offline() {
    let bridge = bridge();
    assert!(matches!(
        bridge
            .provision_session(&ProvisionRequest {
                session_id: " ".to_string(),
                ..ProvisionRequest::new("s", WasiEscalationReason::FullSyscallsRequired)
            })
            .await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn bridge_run_step_rejects_unknown_session_offline() {
    let bridge = bridge();
    let req = WasmtimeStepRequest::new("no-such-session", "true");
    assert!(matches!(
        bridge.run_step(&req).await,
        Err(Error::State(_))
    ));
}

#[tokio::test]
async fn bridge_run_step_validates_command_offline() {
    let bridge = bridge();
    let req = WasmtimeStepRequest::new("sess", "  ");
    assert!(matches!(req.validate(), Err(Error::Invalid(_))));
    // Validation happens before session lookup, so an empty command errors as Invalid
    // even when the session is unknown.
    assert!(matches!(bridge.run_step(&req).await, Err(Error::Invalid(_))));
}

#[tokio::test]
async fn bridge_preopen_validation_offline() {
    let bridge = bridge();
    assert!(matches!(
        bridge.sync_preopen_file("  ", "/tmp/x", b"x").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        bridge.sync_preopen_file("sess", " ", b"x").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        bridge.read_preopen_file("", "/tmp/x").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn bridge_fork_validation_offline() {
    let bridge = bridge();
    let sizing = EscalationSizing::default();
    assert!(matches!(
        bridge
            .fork_parallel_sessions(&ForkRequest {
                ckpt_id: " ".to_string(),
                session_ids: vec!["f".to_string()],
                sizing: sizing.clone(),
            })
            .await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        bridge
            .fork_parallel_sessions(&ForkRequest {
                ckpt_id: "ckpt".to_string(),
                session_ids: vec![],
                sizing: sizing.clone(),
            })
            .await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        bridge
            .fork_parallel_sessions(&ForkRequest {
                ckpt_id: "ckpt".to_string(),
                session_ids: vec!["f".to_string()],
                sizing: EscalationSizing {
                    vcpus: 0,
                    mem_mib: 2048,
                },
            })
            .await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn bridge_destroy_unknown_session_is_idempotent() {
    let bridge = bridge();
    // Unknown session: registry lookup misses, no HTTP call needed, Ok(()).
    assert!(bridge.destroy_session("never-provisioned").await.is_ok());
    assert!(bridge.destroy_all().await.is_ok());
    assert_eq!(bridge.tracked_session_count().await, 0);
}

#[tokio::test]
async fn bridge_from_api_key_succeeds() {
    let bridge = ChronoVmWasmtimeBridge::from_api_key("test-key").expect("bridge");
    assert_eq!(bridge.engine().config().base_url, DEFAULT_BASE_URL);
    let arc_bridge = ChronoVmWasmtimeBridge::arc(engine());
    let _: &ChronoVmEngine = arc_bridge.engine();
}