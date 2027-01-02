use wasmer_chronovm_escalation::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, ChronoVmEngine, ChronoVmWasmerEscalator, CreateSandboxRequest,
    DaemonExec, Error, ErrorKind, EscalationReason, EscalationReceipt, EscalationSpec,
    ExecOutcome, ExecResponse, WasmerKvmEscalator, WorkloadCapabilities, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn escalator() -> ChronoVmWasmerEscalator {
    ChronoVmWasmerEscalator::from_api_key("k").expect("escalator")
}

fn sample_spec() -> EscalationSpec {
    EscalationSpec {
        name: "test-workload".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: 2,
        mem_mib: 2048,
        reason: EscalationReason::NativeBinaryRequired,
    }
}

fn sample_receipt() -> EscalationReceipt {
    EscalationReceipt {
        name: "test".to_string(),
        sandbox_id: "sbx-1".to_string(),
        tier: wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm,
        reason: EscalationReason::NativeBinaryRequired,
        exit_code: 0,
        stdout: "hello\n".to_string(),
        stderr: String::new(),
    }
}

// ExecutionTier tests

#[test]
fn execution_tier_is_kvm_variants() {
    assert!(wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm.is_kvm());
    assert!(!wasmer_chronovm_escalation::ExecutionTier::Tier0Wasi.is_kvm());
}

#[test]
fn execution_tier_as_str_covers_all_variants() {
    assert_eq!(
        wasmer_chronovm_escalation::ExecutionTier::Tier0Wasi.as_str(),
        "tier0_wasi"
    );
    assert_eq!(
        wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm.as_str(),
        "tier1_kvm_micro_vm"
    );
}

#[test]
fn execution_tier_serde_roundtrip() {
    let tier = wasmer_chronovm_escalation::ExecutionTier::Tier0Wasi;
    let json = serde_json::to_string(&tier).expect("json");
    let parsed: wasmer_chronovm_escalation::ExecutionTier = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, tier);
}

// EscalationReason tests

#[test]
fn escalation_reason_as_str_covers_all_variants() {
    assert_eq!(EscalationReason::NativeBinaryRequired.as_str(), "native_binary_required");
    assert_eq!(EscalationReason::KernelSyscallRequired.as_str(), "kernel_syscall_required");
    assert_eq!(EscalationReason::MultiCoreSmpBurst.as_str(), "multi_core_smp_burst");
    assert_eq!(EscalationReason::PersistentFilesystem.as_str(), "persistent_filesystem");
    assert_eq!(EscalationReason::ExplicitKvmPolicy.as_str(), "explicit_kvm_policy");
}

#[test]
fn escalation_reason_serde_roundtrip() {
    let reason = EscalationReason::ExplicitKvmPolicy;
    let json = serde_json::to_string(&reason).expect("json");
    let parsed: EscalationReason = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, reason);
}

// WorkloadCapabilities::decide_tier tests

#[test]
fn capabilities_lightweight_stays_tier0() {
    let caps = WorkloadCapabilities::lightweight();
    let (tier, reason) = caps.decide_tier();
    assert_eq!(tier, wasmer_chronovm_escalation::ExecutionTier::Tier0Wasi);
    assert!(reason.is_none());
}

#[test]
fn capabilities_native_binary_escalates_tier1() {
    let caps = WorkloadCapabilities {
        needs_native_binary: true,
        needs_linux_syscalls: false,
        min_vcpus: 1,
        min_mem_mib: 512,
    };
    let (tier, reason) = caps.decide_tier();
    assert_eq!(tier, wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm);
    assert_eq!(reason, Some(EscalationReason::NativeBinaryRequired));
}

#[test]
fn capabilities_kernel_syscalls_escalates_tier1() {
    let caps = WorkloadCapabilities {
        needs_native_binary: false,
        needs_linux_syscalls: true,
        min_vcpus: 1,
        min_mem_mib: 512,
    };
    let (tier, reason) = caps.decide_tier();
    assert_eq!(tier, wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm);
    assert_eq!(reason, Some(EscalationReason::KernelSyscallRequired));
}

#[test]
fn capabilities_multi_core_escalates_tier1() {
    let caps = WorkloadCapabilities {
        needs_native_binary: false,
        needs_linux_syscalls: false,
        min_vcpus: 4,
        min_mem_mib: 512,
    };
    let (tier, reason) = caps.decide_tier();
    assert_eq!(tier, wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm);
    assert_eq!(reason, Some(EscalationReason::MultiCoreSmpBurst));
}

#[test]
fn capabilities_native_binary_priority_over_syscalls() {
    let caps = WorkloadCapabilities {
        needs_native_binary: true,
        needs_linux_syscalls: true,
        min_vcpus: 1,
        min_mem_mib: 512,
    };
    let (tier, reason) = caps.decide_tier();
    assert_eq!(tier, wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm);
    assert_eq!(reason, Some(EscalationReason::NativeBinaryRequired));
}

#[test]
fn capabilities_syscalls_priority_over_multicore() {
    let caps = WorkloadCapabilities {
        needs_native_binary: false,
        needs_linux_syscalls: true,
        min_vcpus: 4,
        min_mem_mib: 512,
    };
    let (tier, reason) = caps.decide_tier();
    assert_eq!(tier, wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm);
    assert_eq!(reason, Some(EscalationReason::KernelSyscallRequired));
}

#[test]
fn capabilities_all_flags_still_tier1() {
    let caps = WorkloadCapabilities {
        needs_native_binary: true,
        needs_linux_syscalls: true,
        min_vcpus: 8,
        min_mem_mib: 4096,
    };
    let (tier, reason) = caps.decide_tier();
    assert_eq!(tier, wasmer_chronovm_escalation::ExecutionTier::Tier1KvmMicroVm);
    assert_eq!(reason, Some(EscalationReason::NativeBinaryRequired));
}

#[test]
fn capabilities_min_vcpus_one_stays_tier0() {
    let caps = WorkloadCapabilities {
        needs_native_binary: false,
        needs_linux_syscalls: false,
        min_vcpus: 1,
        min_mem_mib: 512,
    };
    let (tier, reason) = caps.decide_tier();
    assert_eq!(tier, wasmer_chronovm_escalation::ExecutionTier::Tier0Wasi);
    assert!(reason.is_none());
}

#[test]
fn capabilities_serde_roundtrip() {
    let caps = WorkloadCapabilities {
        needs_native_binary: true,
        needs_linux_syscalls: false,
        min_vcpus: 2,
        min_mem_mib: 1024,
    };
    let json = serde_json::to_string(&caps).expect("json");
    let parsed: WorkloadCapabilities = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, caps);
}

// EscalationSpec validation tests

#[test]
fn escalation_spec_new_uses_defaults() {
    let spec = EscalationSpec::new("workload", EscalationReason::ExplicitKvmPolicy);
    assert_eq!(spec.name, "workload");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(spec.reason, EscalationReason::ExplicitKvmPolicy);
}

#[test]
fn escalation_spec_validation_success() {
    let spec = sample_spec();
    assert!(spec.validate().is_ok());
}

#[test]
fn escalation_spec_rejects_empty_name() {
    let spec = EscalationSpec {
        name: "   ".to_string(),
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn escalation_spec_rejects_empty_template() {
    let spec = EscalationSpec {
        template: String::new(),
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn escalation_spec_rejects_zero_vcpus() {
    let spec = EscalationSpec {
        vcpus: 0,
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn escalation_spec_rejects_zero_mem() {
    let spec = EscalationSpec {
        mem_mib: 0,
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn escalation_spec_serde_roundtrip() {
    let spec = sample_spec();
    let json = serde_json::to_string(&spec).expect("json");
    let parsed: EscalationSpec = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, spec);
}

// EscalationReceipt serde tests

#[test]
fn escalation_receipt_serde_roundtrip() {
    let receipt = sample_receipt();
    let json = serde_json::to_string(&receipt).expect("json");
    let parsed: EscalationReceipt = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, receipt);
}

// Config tests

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
    assert_eq!(ChronoVmConfig::from_lookup("WASMER_TEST_MISSING_KEY"), None);
}

#[test]
fn config_from_env_requires_api_key() {
    std::env::remove_var("CHRONOVM_API_KEY");
    assert!(matches!(
        ChronoVmConfig::from_env(),
        Err(Error::MissingApiKey)
    ));
}

// ExecOutcome tests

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

// Client helper tests

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("it's"), "'it'\\''s'");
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
fn build_wrapped_command_uses_wasmer_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains(r#"printf '\n__WASMER_CVM_EXIT__:%s\n' "$__rc""#));
}

#[test]
fn build_file_scripts_quote_paths() {
    let write = build_write_file_script("/tmp/a b", "aGVsbG8=");
    assert!(write.contains("mkdir -p \"$(dirname '/tmp/a b')\""));
    assert!(write.contains("base64 -d > '/tmp/a b'"));
    assert_eq!(build_read_file_script("/tmp/a b"), "base64 '/tmp/a b'");
    assert_eq!(build_mkdir_script("/tmp/a b"), "mkdir -p '/tmp/a b'");
}

#[test]
fn extract_exit_code_prefers_wasmer_sentinel_and_strips_lines() {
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
    let (clean, code) = extract_exit_code("ok\n__WASMER_CVM_EXIT__:nope");
    assert_eq!(code, 0);
    assert_eq!(clean, "ok\n");
}

#[test]
fn base64_roundtrip_and_lenient_decode() {
    let bytes = b"hello wasmer\n";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
    assert_eq!(decode_base64_lenient(" aGVsbG8=").as_deref(), Some(b"hello".as_slice()));
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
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
        r#"{"daemon":{"clean_stdout":"hello\n__WASMER_CVM_EXIT__:12\n","stderr":"warn"}}"#,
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

#[test]
fn extract_checkpoint_id_prefers_daemon() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"daemon":{"ckpt_id":"ckpt-daemon"},"ckpt_id":"ckpt-top"}"#)
            .expect("json");
    assert_eq!(
        extract_checkpoint_id(&v).as_deref(),
        Some("ckpt-daemon")
    );
}

#[test]
fn extract_checkpoint_id_falls_back_to_top_level_aliases() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id":"ckpt-alias"}"#).expect("json");
    assert_eq!(
        extract_checkpoint_id(&v).as_deref(),
        Some("ckpt-alias")
    );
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
        map_status_error(reqwest::StatusCode::from_u16(429).expect("status"), "x", "op"),
        Error::Unavailable(_)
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
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

#[tokio::test]
async fn engine_tracks_registered_names_offline() {
    let engine = engine();
    engine.register_sandbox("workload-a", "sbx-a".to_string()).await;
    engine.register_sandbox("workload-b", "sbx-b".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(
        engine.tracked_sandbox_names().await,
        vec!["workload-a".to_string(), "workload-b".to_string()]
    );
}

#[tokio::test]
async fn escalator_offline_fork_validation() {
    let escalator = escalator();
    assert!(matches!(
        escalator.fork_kvm("ckpt", " ", 2, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        escalator.fork_kvm("ckpt", "workload", 0, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        escalator.fork_kvm("ckpt", "workload", 2, 0).await,
        Err(Error::Invalid(_))
    ));
}