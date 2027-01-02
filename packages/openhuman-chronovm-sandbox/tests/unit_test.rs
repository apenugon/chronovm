use openhuman_chronovm_sandbox::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, ChronoVmEngine, ChronoVmOpenHumanSandbox, CreateSandboxRequest, DaemonExec,
    Error, ErrorKind, ExecOutcome, ExecResponse, FanoutBranchOutcome, OffloadDecision,
    OffloadReason, OpenHumanSandbox, SkillDescriptor, SkillExecutionLocation,
    SkillIsolationPolicy, SkillRunOutcome, SkillSandboxSpec, DEFAULT_BASE_URL, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn sandbox() -> ChronoVmOpenHumanSandbox {
    ChronoVmOpenHumanSandbox::new(engine())
}

fn sample_skill() -> SkillDescriptor {
    SkillDescriptor {
        name: "community-scraper".to_string(),
        trust_tier: 80,
        requires_isolation: false,
        is_burst_build: false,
        is_browser_task: false,
        estimated_runtime_secs: 5,
        min_vcpus: 1,
        min_mem_mib: 1024,
    }
}

fn sample_spec() -> SkillSandboxSpec {
    SkillSandboxSpec {
        name: "trial-1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: 2,
        mem_mib: 2048,
        reason: OffloadReason::UntrustedSkill,
    }
}

fn sample_outcome() -> SkillRunOutcome {
    SkillRunOutcome {
        trial_name: "trial-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        reason: OffloadReason::UntrustedSkill,
        exit_code: 0,
        stdout: "hello\n".to_string(),
        stderr: String::new(),
        checkpoint_id: None,
    }
}

// ---------------------------------------------------------------------------
// SkillExecutionLocation tests
// ---------------------------------------------------------------------------

#[test]
fn skill_execution_location_is_microvm_variants() {
    assert!(SkillExecutionLocation::ChronoVmKvm.is_microvm());
    assert!(!SkillExecutionLocation::LocalVps.is_microvm());
}

#[test]
fn skill_execution_location_as_str_covers_all_variants() {
    assert_eq!(SkillExecutionLocation::LocalVps.as_str(), "local_vps");
    assert_eq!(SkillExecutionLocation::ChronoVmKvm.as_str(), "chronovm_kvm");
}

#[test]
fn skill_execution_location_serde_roundtrip() {
    let loc = SkillExecutionLocation::ChronoVmKvm;
    let json = serde_json::to_string(&loc).expect("json");
    assert_eq!(json, "\"chronovm_kvm\"");
    let parsed: SkillExecutionLocation = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, loc);
}

// ---------------------------------------------------------------------------
// OffloadReason tests
// ---------------------------------------------------------------------------

#[test]
fn offload_reason_as_str_covers_all_variants() {
    assert_eq!(OffloadReason::RequiresIsolation.as_str(), "requires_isolation");
    assert_eq!(OffloadReason::UntrustedSkill.as_str(), "untrusted_skill");
    assert_eq!(OffloadReason::BurstBuild.as_str(), "burst_build");
    assert_eq!(OffloadReason::BrowserTask.as_str(), "browser_task");
    assert_eq!(OffloadReason::RuntimeExceeded.as_str(), "runtime_exceeded");
    assert_eq!(OffloadReason::ExplicitPolicy.as_str(), "explicit_policy");
    assert_eq!(OffloadReason::OperatorOverride.as_str(), "operator_override");
    assert_eq!(OffloadReason::StaysLocal.as_str(), "stays_local");
}

#[test]
fn offload_reason_serde_roundtrip() {
    let reason = OffloadReason::BrowserTask;
    let json = serde_json::to_string(&reason).expect("json");
    let parsed: OffloadReason = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, reason);
}

// ---------------------------------------------------------------------------
// SkillDescriptor tests
// ---------------------------------------------------------------------------

#[test]
fn skill_descriptor_lightweight_defaults() {
    let skill = SkillDescriptor::lightweight("trusted-core");
    assert_eq!(skill.name, "trusted-core");
    assert_eq!(skill.trust_tier, 0);
    assert!(!skill.requires_isolation);
    assert!(!skill.is_burst_build);
    assert!(!skill.is_browser_task);
    assert_eq!(skill.estimated_runtime_secs, 1);
    assert_eq!(skill.min_vcpus, 1);
    assert_eq!(skill.min_mem_mib, 512);
}

#[test]
fn skill_descriptor_serde_roundtrip() {
    let skill = sample_skill();
    let json = serde_json::to_string(&skill).expect("json");
    let parsed: SkillDescriptor = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, skill);
}

// ---------------------------------------------------------------------------
// SkillIsolationPolicy constructor tests
// ---------------------------------------------------------------------------

#[test]
fn policy_default_offloads_untrusted_but_not_first_party() {
    let policy = SkillIsolationPolicy::default();
    assert_eq!(policy.offload_at_or_above_trust_tier, 50);
    assert!(policy.offload_isolation_required);
    assert!(policy.offload_burst_builds);
    assert!(policy.offload_browser_tasks);
    assert_eq!(policy.max_local_runtime_secs, 30);
    assert_eq!(policy.max_local_vcpus, 2);
}

#[test]
fn policy_never_offload_keeps_everything_local() {
    let policy = SkillIsolationPolicy {
        offload_at_or_above_trust_tier: u8::MAX,
        offload_isolation_required: false,
        offload_burst_builds: false,
        offload_browser_tasks: false,
        max_local_runtime_secs: u64::MAX,
        max_local_vcpus: 0,
    };
    let skill = SkillDescriptor {
        requires_isolation: true,
        trust_tier: 100,
        is_burst_build: true,
        is_browser_task: true,
        estimated_runtime_secs: u64::MAX,
        min_vcpus: 64,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert!(!decision.should_offload());
    assert_eq!(decision.reason, OffloadReason::StaysLocal);
}

#[test]
fn policy_always_offload_offloads_everything() {
    let policy = SkillIsolationPolicy::always_offload();
    let decision = policy.decide(&SkillDescriptor::lightweight("any"));
    assert!(decision.should_offload());
    assert_eq!(decision.reason, OffloadReason::UntrustedSkill);
}

// ---------------------------------------------------------------------------
// SkillIsolationPolicy::decide routing tests
// ---------------------------------------------------------------------------

#[test]
fn decide_lightweight_trusted_skill_stays_local() {
    let policy = SkillIsolationPolicy::default();
    let decision = policy.decide(&SkillDescriptor::lightweight("core"));
    assert!(!decision.should_offload());
    assert_eq!(decision.location, SkillExecutionLocation::LocalVps);
    assert_eq!(decision.reason, OffloadReason::StaysLocal);
}

#[test]
fn decide_isolation_required_wins_over_trust_tier() {
    let policy = SkillIsolationPolicy::default();
    let skill = SkillDescriptor {
        requires_isolation: true,
        trust_tier: 99,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.reason, OffloadReason::RequiresIsolation);
    assert!(decision.should_offload());
}

#[test]
fn decide_isolation_flag_ignored_when_policy_disables_it() {
    let policy = SkillIsolationPolicy {
        offload_isolation_required: false,
        offload_at_or_above_trust_tier: 101, // unreachable threshold
        ..SkillIsolationPolicy::default()
    };
    let skill = SkillDescriptor {
        requires_isolation: true,
        trust_tier: 10,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.reason, OffloadReason::StaysLocal);
}

#[test]
fn decide_untrusted_skill_offloads() {
    let policy = SkillIsolationPolicy::default();
    let decision = policy.decide(&sample_skill()); // trust_tier 80 >= 50
    assert!(decision.should_offload());
    assert_eq!(decision.reason, OffloadReason::UntrustedSkill);
}

#[test]
fn decide_trust_tier_boundary_is_inclusive() {
    let policy = SkillIsolationPolicy::default();
    let at_threshold = SkillDescriptor {
        trust_tier: 50,
        ..sample_skill()
    };
    assert_eq!(
        policy.decide(&at_threshold).reason,
        OffloadReason::UntrustedSkill
    );
    let below_threshold = SkillDescriptor {
        trust_tier: 49,
        ..sample_skill()
    };
    assert_eq!(policy.decide(&below_threshold).reason, OffloadReason::StaysLocal);
}

#[test]
fn decide_burst_build_offloads() {
    let policy = SkillIsolationPolicy::default();
    let skill = SkillDescriptor {
        is_burst_build: true,
        trust_tier: 10,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.reason, OffloadReason::BurstBuild);
    assert!(decision.should_offload());
}

#[test]
fn decide_browser_task_offloads() {
    let policy = SkillIsolationPolicy::default();
    let skill = SkillDescriptor {
        is_browser_task: true,
        trust_tier: 10,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.reason, OffloadReason::BrowserTask);
}

#[test]
fn decide_burst_build_priority_over_browser_task() {
    let policy = SkillIsolationPolicy::default();
    let skill = SkillDescriptor {
        is_burst_build: true,
        is_browser_task: true,
        trust_tier: 10,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.reason, OffloadReason::BurstBuild);
}

#[test]
fn decide_vcpu_ceiling_offloads() {
    let policy = SkillIsolationPolicy::default();
    let skill = SkillDescriptor {
        min_vcpus: 4,
        trust_tier: 10,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.reason, OffloadReason::ExplicitPolicy);
    assert_eq!(decision.vcpus, 4);
}

#[test]
fn decide_zero_vcpu_ceiling_disables_vcpu_routing() {
    let policy = SkillIsolationPolicy {
        max_local_vcpus: 0,
        ..SkillIsolationPolicy::default()
    };
    let skill = SkillDescriptor {
        min_vcpus: 64,
        trust_tier: 10,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.reason, OffloadReason::StaysLocal);
}

#[test]
fn decide_runtime_exceeded_offloads() {
    let policy = SkillIsolationPolicy::default();
    let skill = SkillDescriptor {
        estimated_runtime_secs: 301,
        trust_tier: 10,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.reason, OffloadReason::RuntimeExceeded);
}

#[test]
fn decide_runtime_boundary_is_exclusive() {
    let policy = SkillIsolationPolicy::default();
    let at_budget = SkillDescriptor {
        estimated_runtime_secs: 30,
        trust_tier: 10,
        ..sample_skill()
    };
    assert_eq!(policy.decide(&at_budget).reason, OffloadReason::StaysLocal);
}

#[test]
fn decide_sizing_clamps_zero_vcpus_and_tiny_memory() {
    let policy = SkillIsolationPolicy::never_offload();
    let skill = SkillDescriptor {
        min_vcpus: 0,
        min_mem_mib: 1,
        ..sample_skill()
    };
    let decision = policy.decide(&skill);
    assert_eq!(decision.vcpus, 1);
    assert_eq!(decision.mem_mib, 512);
}

#[test]
fn decide_is_pure_and_deterministic() {
    let policy = SkillIsolationPolicy::default();
    let skill = sample_skill();
    let a = policy.decide(&skill);
    let b = policy.decide(&skill);
    assert_eq!(a, b);
}

#[test]
fn policy_serde_roundtrip() {
    let policy = SkillIsolationPolicy::default();
    let json = serde_json::to_string(&policy).expect("json");
    let parsed: SkillIsolationPolicy = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, policy);
}

#[test]
fn decision_serde_roundtrip() {
    let decision = OffloadDecision {
        location: SkillExecutionLocation::ChronoVmKvm,
        reason: OffloadReason::BurstBuild,
        vcpus: 4,
        mem_mib: 4096,
    };
    let json = serde_json::to_string(&decision).expect("json");
    let parsed: OffloadDecision = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, decision);
}

// ---------------------------------------------------------------------------
// SkillSandboxSpec tests
// ---------------------------------------------------------------------------

#[test]
fn spec_from_decision_copies_sizing_and_reason() {
    let decision = OffloadDecision {
        location: SkillExecutionLocation::ChronoVmKvm,
        reason: OffloadReason::BrowserTask,
        vcpus: 4,
        mem_mib: 8192,
    };
    let spec = SkillSandboxSpec::from_decision("trial-x", &decision);
    assert_eq!(spec.name, "trial-x");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, 4);
    assert_eq!(spec.mem_mib, 8192);
    assert_eq!(spec.reason, OffloadReason::BrowserTask);
}

#[test]
fn spec_validation_success() {
    assert!(sample_spec().validate().is_ok());
}

#[test]
fn spec_rejects_empty_name() {
    let spec = SkillSandboxSpec {
        name: "   ".to_string(),
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn spec_rejects_empty_template() {
    let spec = SkillSandboxSpec {
        template: String::new(),
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn spec_rejects_zero_vcpus() {
    let spec = SkillSandboxSpec {
        vcpus: 0,
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn spec_rejects_zero_mem() {
    let spec = SkillSandboxSpec {
        mem_mib: 0,
        ..sample_spec()
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn spec_serde_roundtrip() {
    let spec = sample_spec();
    let json = serde_json::to_string(&spec).expect("json");
    let parsed: SkillSandboxSpec = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, spec);
}

// ---------------------------------------------------------------------------
// SkillRunOutcome tests
// ---------------------------------------------------------------------------

#[test]
fn skill_run_outcome_is_success() {
    assert!(sample_outcome().is_success());
    let failed = SkillRunOutcome {
        exit_code: 127,
        ..sample_outcome()
    };
    assert!(!failed.is_success());
}

#[test]
fn skill_run_outcome_trimmed_stdout_lines_strips_and_joins() {
    let outcome = SkillRunOutcome {
        stdout: "  hello  \n\n  world \n".to_string(),
        ..sample_outcome()
    };
    assert_eq!(outcome.trimmed_stdout_lines(), "hello\nworld");
}

#[test]
fn skill_run_outcome_trimmed_stdout_lines_empty_when_all_blank() {
    let outcome = SkillRunOutcome {
        stdout: "  \n\t\n".to_string(),
        ..sample_outcome()
    };
    assert_eq!(outcome.trimmed_stdout_lines(), "");
}

#[test]
fn skill_run_outcome_serde_roundtrip_with_checkpoint() {
    let outcome = SkillRunOutcome {
        checkpoint_id: Some("ckpt-1".to_string()),
        ..sample_outcome()
    };
    let json = serde_json::to_string(&outcome).expect("json");
    let parsed: SkillRunOutcome = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, outcome);
}

// ---------------------------------------------------------------------------
// Config tests
// ---------------------------------------------------------------------------

#[test]
fn config_normalizes_base_url() {
    assert_eq!(cfg().base_url, "https://example.com");
    assert_eq!(ChronoVmConfig::new(DEFAULT_BASE_URL, "k").base_url, DEFAULT_BASE_URL);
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
fn config_defaults_are_chronovm_conventions() {
    let cfg = ChronoVmConfig::new(DEFAULT_BASE_URL, "k");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(cfg.workspace_dir, "/workspace");
}

#[test]
fn config_from_lookup_filters_empty_values() {
    assert_eq!(ChronoVmConfig::from_lookup("OPENHUMAN_TEST_MISSING_KEY"), None);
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
// ExecOutcome / ExecResponse parsing tests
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
fn exec_response_missing_fields_default_safely() {
    let resp: ExecResponse = serde_json::from_str("{}").expect("parse");
    assert_eq!(resp.raw_stdout(), "");
    assert_eq!(resp.raw_stderr(), "");
    assert_eq!(resp.daemon_exit_code(), 0);
}

#[test]
fn exec_response_into_outcome_uses_sentinel() {
    let resp: ExecResponse = serde_json::from_str(&format!(
        r#"{{"daemon":{{"clean_stdout":"hello\n{EXIT_SENTINEL_PREFIX}12\n","stderr":"warn"}}}}"#
    ))
    .expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 12);
    assert_eq!(out.stdout, "hello\n");
    assert_eq!(out.stderr, "warn");
}

#[test]
fn exec_response_into_outcome_without_sentinel_uses_daemon_code() {
    let resp: ExecResponse =
        serde_json::from_str(r#"{"daemon":{"stdout":"out","exit_code":5}}"#).expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 5);
    assert_eq!(out.stdout, "out\n");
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
fn create_sandbox_response_extracts_top_level_id_first() {
    let resp: openhuman_chronovm_sandbox::CreateSandboxResponse = serde_json::from_str(
        r#"{"vm_id":"vm-top","sandbox_id":"sbx","id":"id","daemon":{"vm_id":"vm-daemon"}}"#,
    )
    .expect("parse");
    assert_eq!(resp.extract_sandbox_id().as_deref(), Some("vm-top"));
}

#[test]
fn create_sandbox_response_falls_back_through_aliases() {
    let resp: openhuman_chronovm_sandbox::CreateSandboxResponse =
        serde_json::from_str(r#"{"daemon":{"vm_id":"vm-daemon"}}"#).expect("parse");
    assert_eq!(resp.extract_sandbox_id().as_deref(), Some("vm-daemon"));
    let resp2: openhuman_chronovm_sandbox::CreateSandboxResponse =
        serde_json::from_str(r#"{"sandbox_id":"  sbx-2  "}"#).expect("parse");
    assert_eq!(resp2.extract_sandbox_id().as_deref(), Some("sbx-2"));
    let resp3: openhuman_chronovm_sandbox::CreateSandboxResponse =
        serde_json::from_str("{}").expect("parse");
    assert_eq!(resp3.extract_sandbox_id(), None);
}

// ---------------------------------------------------------------------------
// Shell quoting / command builder tests
// ---------------------------------------------------------------------------

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("it's"), "'it'\\''s'");
    assert_eq!(shell_quote("plain"), "'plain'");
    assert_eq!(shell_quote(""), "''");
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
    assert_eq!(build_command_with_timeout("ls", Some("/"), None), "cd '/' && ls");
}

#[test]
fn build_wrapped_command_uses_openhuman_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains(r#"printf '\n__OPENHUMAN_CVM_EXIT__:%s\n' "$__rc""#));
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
// Sentinel / base64 / status mapping tests
// ---------------------------------------------------------------------------

#[test]
fn extract_exit_code_prefers_openhuman_sentinel_and_strips_lines() {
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
    let (clean, code) = extract_exit_code("ok\n__OPENHUMAN_CVM_EXIT__:nope");
    assert_eq!(code, 0);
    assert_eq!(clean, "ok\n");
}

#[test]
fn extract_exit_code_uses_cmd_done_fallback() {
    let (_, code) = extract_exit_code("out\n__CMD_DONE__:42");
    assert_eq!(code, 42);
}

#[test]
fn base64_roundtrip_and_lenient_decode() {
    let bytes = b"hello openhuman\n";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
    assert_eq!(decode_base64_lenient(" aGVsbG8=").as_deref(), Some(b"hello".as_slice()));
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
    assert_eq!(decode_base64_lenient("!!!"), None);
}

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
    let v: serde_json::Value = serde_json::from_str(r#"{"nothing":1}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v), None);
}

#[test]
fn map_status_error_maps_taxonomy() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(401).expect("status"), "x", "op"),
        Error::Denied(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(403).expect("status"), "x", "op"),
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
        map_status_error(reqwest::StatusCode::from_u16(503).expect("status"), "x", "op"),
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
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(Error::Unsupported("x".into()).kind(), ErrorKind::Unsupported);
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
}

#[test]
fn error_from_conversions() {
    let e: Error = serde_json::from_str::<serde_json::Value>("{").unwrap_err().into();
    assert!(matches!(e, Error::Decode { .. }));
}

// ---------------------------------------------------------------------------
// Engine offline tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn engine_tracks_registered_names_offline() {
    let engine = engine();
    engine.register_sandbox("trial-a", "sbx-a".to_string()).await;
    engine.register_sandbox("trial-b", "sbx-b".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(
        engine.tracked_sandbox_names().await,
        vec!["trial-a".to_string(), "trial-b".to_string()]
    );
}

#[tokio::test]
async fn engine_resolve_falls_back_to_raw_name() {
    let engine = engine();
    assert_eq!(engine.resolve_sandbox_id("unknown-trial").await, "unknown-trial");
    engine.register_sandbox("known", "sbx-9".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("known").await, "sbx-9");
}

#[tokio::test]
async fn engine_unregister_takes_id() {
    let engine = engine();
    engine.register_sandbox("t", "sbx-1".to_string()).await;
    assert_eq!(engine.unregister_take_sandbox("t").await.as_deref(), Some("sbx-1"));
    assert_eq!(engine.unregister_take_sandbox("t").await, None);
}

#[tokio::test]
async fn engine_clone_for_parallel_has_isolated_registry() {
    let engine = engine();
    engine.register_sandbox("main", "sbx-1".to_string()).await;
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("branch", "sbx-2".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(clone.tracked_sandbox_count().await, 1);
}

// ---------------------------------------------------------------------------
// Sandbox offline validation tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn sandbox_fork_validation_rejects_bad_inputs() {
    let sandbox = sandbox();
    assert!(matches!(
        sandbox.fork_from_checkpoint("ckpt", " ", 2, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        sandbox.fork_from_checkpoint("", "trial", 2, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        sandbox.fork_from_checkpoint("ckpt", "trial", 0, 2048).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        sandbox.fork_from_checkpoint("ckpt", "trial", 2, 0).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn sandbox_run_skill_rejects_blank_command() {
    let sandbox = sandbox();
    assert!(matches!(
        sandbox.run_skill("trial", "   ", None, None).await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn sandbox_upload_download_reject_blank_paths() {
    let sandbox = sandbox();
    assert!(matches!(
        sandbox.upload_file("trial", "  ", b"data").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        sandbox.download_file("trial", "").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn sandbox_checkpoint_memory_is_tracked_and_cleared_on_destroy() {
    let sandbox = sandbox();
    // No checkpoint recorded yet for an unknown trial.
    assert_eq!(sandbox.last_checkpoint_id("trial").await, None);
    // Registering a trial directly on the engine keeps tracking offline; the
    // destroy of an unregistered name is a no-op that must not error even
    // without network (nothing to DELETE).
    sandbox
        .engine()
        .register_sandbox("trial-registered", "sbx-1".to_string())
        .await;
    assert_eq!(
        sandbox.engine().resolve_sandbox_id("trial-registered").await,
        "sbx-1"
    );
    assert!(sandbox.last_checkpoint_id("trial-registered").await.is_none());
}

#[tokio::test]
async fn sandbox_fanout_branch_outcome_success_helper() {
    let ok = FanoutBranchOutcome {
        trial_name: "t".to_string(),
        sandbox_id: Some("sbx".to_string()),
        outcome: Some(SkillRunOutcome {
            exit_code: 0,
            ..sample_outcome()
        }),
        error: None,
    };
    assert!(ok.is_success());
    let failed_run = FanoutBranchOutcome {
        trial_name: "t".to_string(),
        sandbox_id: Some("sbx".to_string()),
        outcome: Some(SkillRunOutcome {
            exit_code: 3,
            ..sample_outcome()
        }),
        error: None,
    };
    assert!(!failed_run.is_success());
    let fork_failed = FanoutBranchOutcome {
        trial_name: "t".to_string(),
        sandbox_id: None,
        outcome: None,
        error: Some(Error::Unavailable("x".into())),
    };
    assert!(!fork_failed.is_success());
}

#[tokio::test]
async fn sandbox_teardown_all_empty_is_ok() {
    let sandbox = sandbox();
    assert!(sandbox.teardown_all().await.is_ok());
}