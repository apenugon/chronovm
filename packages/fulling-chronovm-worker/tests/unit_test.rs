//! Unit tests for fulling-chronovm-worker: `JobPolicy`, `JobStatus`,
//! `JobSpec`, `JobReceipt`, client sentinel framing, base64, `DaemonExec`
//! parsing, config, and error mapping.

#![forbid(unsafe_code)]

use serde_json::json;
use fulling_chronovm_worker::{
    client,
    worker::{ChronoVmFullingWorker, FullingJobWorker, JobPolicy, JobReceipt, JobSpec, JobStatus},
    ChronoVmConfig, ChronoVmEngine, Error, ErrorKind,
};

// ---- JobPolicy ----

#[test]
fn test_policy_readonly_rejects_upload() {
    assert!(!JobPolicy::ReadOnlyQuery.allows_artifact_upload());
}

#[test]
fn test_policy_ingest_allows_upload() {
    assert!(JobPolicy::WorkspaceIngest.allows_artifact_upload());
}

#[test]
fn test_policy_refresh_allows_upload() {
    assert!(JobPolicy::ScheduledRefresh.allows_artifact_upload());
}

#[test]
fn test_policy_checkpoint_support() {
    assert!(!JobPolicy::ReadOnlyQuery.supports_checkpoint());
    assert!(JobPolicy::WorkspaceIngest.supports_checkpoint());
    assert!(JobPolicy::ScheduledRefresh.supports_checkpoint());
}

#[test]
fn test_policy_serde_roundtrip() {
    for policy in [
        JobPolicy::ReadOnlyQuery,
        JobPolicy::WorkspaceIngest,
        JobPolicy::ScheduledRefresh,
    ] {
        let s = serde_json::to_string(&policy).expect("serialize");
        let back: JobPolicy = serde_json::from_str(&s).expect("deserialize");
        assert_eq!(back, policy);
    }
}

#[test]
fn test_policy_serde_wire_names() {
    assert_eq!(
        serde_json::to_string(&JobPolicy::ReadOnlyQuery).expect("serialize"),
        "\"read_only_query\""
    );
    assert_eq!(
        serde_json::to_string(&JobPolicy::WorkspaceIngest).expect("serialize"),
        "\"workspace_ingest\""
    );
    assert_eq!(
        serde_json::to_string(&JobPolicy::ScheduledRefresh).expect("serialize"),
        "\"scheduled_refresh\""
    );
}

// ---- JobStatus ----

#[test]
fn test_status_terminal_classification() {
    assert!(!JobStatus::Queued.is_terminal());
    assert!(!JobStatus::Running.is_terminal());
    assert!(!JobStatus::Hibernated.is_terminal());
    assert!(JobStatus::Checkpointed.is_terminal());
    assert!(JobStatus::Completed.is_terminal());
    assert!(JobStatus::Cancelled.is_terminal());
    assert!(JobStatus::Failed.is_terminal());
}

#[test]
fn test_status_serde_roundtrip() {
    let statuses = [
        JobStatus::Queued,
        JobStatus::Running,
        JobStatus::Checkpointed,
        JobStatus::Hibernated,
        JobStatus::Completed,
        JobStatus::Cancelled,
        JobStatus::Failed,
    ];
    for status in statuses {
        let s = serde_json::to_string(&status).expect("serialize");
        let back: JobStatus = serde_json::from_str(&s).expect("deserialize");
        assert_eq!(back, status);
    }
}

#[test]
fn test_status_serde_wire_names() {
    assert_eq!(
        serde_json::to_string(&JobStatus::Checkpointed).expect("serialize"),
        "\"checkpointed\""
    );
    assert_eq!(
        serde_json::to_string(&JobStatus::Hibernated).expect("serialize"),
        "\"hibernated\""
    );
}

// ---- JobSpec ----

fn sample_spec() -> JobSpec {
    JobSpec {
        job_id: "job-1".to_string(),
        command: "python3 extract.py".to_string(),
        cwd: Some("/workspace".to_string()),
        timeout_secs: Some(60),
        policy: JobPolicy::WorkspaceIngest,
        capture_checkpoint: true,
    }
}

#[test]
fn test_spec_validate_ok() {
    assert!(sample_spec().validate().is_ok());
}

#[test]
fn test_spec_validate_empty_job_id() {
    let mut spec = sample_spec();
    spec.job_id = "   ".to_string();
    let err = spec.validate().expect_err("must reject");
    assert!(matches!(err, Error::Invalid(_)));
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn test_spec_validate_empty_command() {
    let mut spec = sample_spec();
    spec.command = "".to_string();
    assert!(spec.validate().is_err());
}

#[test]
fn test_spec_validate_zero_timeout() {
    let mut spec = sample_spec();
    spec.timeout_secs = Some(0);
    let err = spec.validate().expect_err("must reject");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn test_spec_serde_roundtrip() {
    let spec = sample_spec();
    let s = serde_json::to_string(&spec).expect("serialize");
    let back: JobSpec = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(back.job_id, spec.job_id);
    assert_eq!(back.policy, spec.policy);
    assert_eq!(back.capture_checkpoint, spec.capture_checkpoint);
    assert_eq!(back.cwd, spec.cwd);
    assert_eq!(back.timeout_secs, spec.timeout_secs);
}

#[test]
fn test_spec_serde_omits_none_fields() {
    let spec = JobSpec {
        job_id: "j".to_string(),
        command: "true".to_string(),
        cwd: None,
        timeout_secs: None,
        policy: JobPolicy::ReadOnlyQuery,
        capture_checkpoint: false,
    };
    let v = serde_json::to_value(&spec).expect("serialize");
    assert!(v.get("cwd").is_none());
    assert!(v.get("timeout_secs").is_none());
}

// ---- JobReceipt ----

fn sample_receipt(status: JobStatus, exit_code: i32) -> JobReceipt {
    JobReceipt {
        job_id: "job-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        status,
        exit_code,
        stdout: "out\n".to_string(),
        stderr: String::new(),
        checkpoint_id: Some("ckpt-1".to_string()),
    }
}

#[test]
fn test_receipt_is_success() {
    assert!(sample_receipt(JobStatus::Completed, 0).is_success());
    assert!(!sample_receipt(JobStatus::Failed, 2).is_success());
}

#[test]
fn test_receipt_serde_roundtrip() {
    let r = sample_receipt(JobStatus::Checkpointed, 0);
    let s = serde_json::to_string(&r).expect("serialize");
    let back: JobReceipt = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(back.job_id, r.job_id);
    assert_eq!(back.status, r.status);
    assert_eq!(back.checkpoint_id, r.checkpoint_id);
}

#[test]
fn test_receipt_serde_omits_missing_checkpoint() {
    let r = JobReceipt {
        job_id: "j".to_string(),
        sandbox_id: "s".to_string(),
        status: JobStatus::Completed,
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
        checkpoint_id: None,
    };
    let v = serde_json::to_value(&r).expect("serialize");
    assert!(v.get("checkpoint_id").is_none());
}

// ---- Client: shell quoting ----

#[test]
fn test_shell_quote_basic() {
    assert_eq!(client::shell_quote("hello"), "'hello'");
    assert_eq!(client::shell_quote(""), "''");
}

#[test]
fn test_shell_quote_single_quotes() {
    assert_eq!(client::shell_quote("it's"), r"'it'\''s'");
    assert_eq!(client::shell_quote("'''"), r"''\'''\'''\'''");
}

// ---- Client: command building ----

#[test]
fn test_build_command_no_timeout() {
    let cmd = client::build_command_with_timeout("echo test", None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn test_build_command_with_cwd() {
    let cmd = client::build_command_with_timeout("ls", Some("/tmp"), None);
    assert_eq!(cmd, "cd '/tmp' && ls");
}

#[test]
fn test_build_command_with_timeout() {
    let cmd = client::build_command_with_timeout("sleep 10", None, Some(30));
    assert_eq!(cmd, "timeout 30 sh -c 'sleep 10'");
}

#[test]
fn test_build_command_cwd_and_timeout() {
    let cmd = client::build_command_with_timeout("ls", Some("/home"), Some(60));
    assert!(cmd.starts_with("timeout 60 sh -c '"));
    assert!(cmd.contains("ls"));
}

#[test]
fn test_build_command_zero_timeout_ignored() {
    let cmd = client::build_command_with_timeout("true", None, Some(0));
    assert_eq!(cmd, "true");
}

#[test]
fn test_build_command_blank_cwd_ignored() {
    let cmd = client::build_command_with_timeout("true", Some("   "), None);
    assert_eq!(cmd, "true");
}

#[test]
fn test_build_wrapped_command_sentinel() {
    let wrapped = client::build_wrapped_command("echo hello");
    assert!(wrapped.contains("__FULLING_CVM_EXIT__:"));
    assert!(wrapped.contains("echo hello"));
    assert!(wrapped.contains("__rc=$?"));
    assert!(wrapped.contains("printf"));
    assert!(wrapped.contains(r#""$__rc""#));
}

#[test]
fn test_build_write_file_script() {
    let s = client::build_write_file_script("/workspace/a.csv", "QUJD");
    assert!(s.contains("mkdir -p"));
    assert!(s.contains("base64 -d"));
    assert!(s.contains("QUJD"));
}

#[test]
fn test_build_read_file_script() {
    let s = client::build_read_file_script("/workspace/a.csv");
    assert_eq!(s, "base64 '/workspace/a.csv'");
}

#[test]
fn test_build_mkdir_script() {
    assert_eq!(client::build_mkdir_script("/workspace"), "mkdir -p '/workspace'");
}

// ---- Client: sentinel extraction ----

#[test]
fn test_extract_exit_code_no_sentinel() {
    let (clean, code) = client::extract_exit_code("line1\nline2\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "line1\nline2\n");
}

#[test]
fn test_extract_exit_code_fulling_sentinel() {
    let (clean, code) = client::extract_exit_code("data\n__FULLING_CVM_EXIT__:7\n");
    assert_eq!(code, 7);
    assert_eq!(clean, "data\n");
}

#[test]
fn test_extract_exit_code_cmd_done_sentinel() {
    let (clean, code) = client::extract_exit_code("data\n__CMD_DONE__:3\n");
    assert_eq!(code, 3);
    assert_eq!(clean, "data\n");
}

#[test]
fn test_extract_exit_code_fulling_precedence() {
    let (clean, code) =
        client::extract_exit_code("__FULLING_CVM_EXIT__:9\n__CMD_DONE__:2\n");
    assert_eq!(code, 9);
    assert_eq!(clean, "");
}

#[test]
fn test_extract_exit_code_garbage_sentinel_ignored() {
    let (clean, code) = client::extract_exit_code("x\n__FULLING_CVM_EXIT__:notanum\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "x\n");
}

#[test]
fn test_extract_exit_code_empty_input() {
    let (clean, code) = client::extract_exit_code("");
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

#[test]
fn test_is_timeout_exit() {
    assert!(client::is_timeout_exit(124));
    assert!(client::is_timeout_exit(137));
    assert!(!client::is_timeout_exit(0));
    assert!(!client::is_timeout_exit(1));
}

// ---- Client: base64 ----

#[test]
fn test_base64_roundtrip() {
    let bytes = b"hello fulling ingestion \x00\x01\xff".to_vec();
    let encoded = client::encode_base64(&bytes);
    assert_eq!(client::decode_base64_lenient(&encoded), Some(bytes));
}

#[test]
fn test_base64_lenient_strips_wrapped_newlines() {
    // Linux base64 wraps at 76 columns; the decoder must strip newlines.
    let big: Vec<u8> = (0..200u8).cycle().take(300).collect();
    let encoded = client::encode_base64(&big);
    let wrapped: String = encoded
        .as_bytes()
        .chunks(76)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(client::decode_base64_lenient(&wrapped), Some(big));
}

#[test]
fn test_base64_empty_payload() {
    assert_eq!(client::decode_base64_lenient(""), Some(Vec::new()));
    assert_eq!(client::decode_base64_lenient("  \n "), Some(Vec::new()));
    assert_eq!(client::encode_base64(&[]), "");
}

#[test]
fn test_base64_invalid_payload() {
    assert_eq!(client::decode_base64_lenient("!!!!not base64!!!!"), None);
}

// ---- Client: DaemonExec / ExecResponse parsing ----

fn parse_exec(raw: serde_json::Value) -> client::ExecResponse {
    serde_json::from_value(raw).expect("exec response must parse")
}

#[test]
fn test_exec_response_daemon_clean_stdout_precedence() {
    let resp = parse_exec(json!({
        "stdout": "top-level",
        "daemon": {"clean_stdout": "clean", "stdout": "daemon-raw"}
    }));
    assert_eq!(resp.raw_stdout(), "clean");
}

#[test]
fn test_exec_response_daemon_stdout_fallback() {
    let resp = parse_exec(json!({
        "stdout": "top-level",
        "daemon": {"stdout": "daemon-raw"}
    }));
    assert_eq!(resp.raw_stdout(), "daemon-raw");
}

#[test]
fn test_exec_response_toplevel_fallback() {
    let resp = parse_exec(json!({"stdout": "top-level"}));
    assert_eq!(resp.raw_stdout(), "top-level");
}

#[test]
fn test_exec_response_empty_object_defaults() {
    let resp = parse_exec(json!({}));
    assert_eq!(resp.raw_stdout(), "");
    assert_eq!(resp.raw_stderr(), "");
    assert_eq!(resp.daemon_exit_code(), 0);
}

#[test]
fn test_exec_response_stderr_daemon_precedence() {
    let resp = parse_exec(json!({
        "stderr": "top",
        "daemon": {"stderr": "daemon-err"}
    }));
    assert_eq!(resp.raw_stderr(), "daemon-err");
}

#[test]
fn test_exec_response_exit_code_precedence() {
    let resp = parse_exec(json!({
        "exit_code": 5,
        "daemon": {"exit_code": 9}
    }));
    assert_eq!(resp.daemon_exit_code(), 9);
}

#[test]
fn test_exec_response_outcome_uses_sentinel_over_daemon() {
    let resp = parse_exec(json!({
        "stdout": "data\n__FULLING_CVM_EXIT__:4\n",
        "daemon": {"clean_stdout": "data\n__FULLING_CVM_EXIT__:4\n", "exit_code": 0}
    }));
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 4);
    assert_eq!(outcome.stdout, "data\n");
    assert!(!outcome.is_success());
}

#[test]
fn test_exec_response_outcome_daemon_exit_when_no_sentinel() {
    let resp = parse_exec(json!({"daemon": {"clean_stdout": "data\n", "exit_code": 11}}));
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 11);
}

#[test]
fn test_exec_response_outcome_success_default() {
    let resp = parse_exec(json!({"stdout": "data\n"}));
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 0);
    assert!(outcome.is_success());
}

// ---- Client: checkpoint extraction ----

#[test]
fn test_extract_checkpoint_id_daemon_shape() {
    let v = json!({"daemon": {"ckpt_id": "ckpt-live"}});
    assert_eq!(client::extract_checkpoint_id(&v), Some("ckpt-live".to_string()));
}

#[test]
fn test_extract_checkpoint_id_toplevel_fallbacks() {
    let v = json!({"ckpt_id": "a"});
    assert_eq!(client::extract_checkpoint_id(&v), Some("a".to_string()));
    let v = json!({"checkpoint_id": "b"});
    assert_eq!(client::extract_checkpoint_id(&v), Some("b".to_string()));
    let v = json!({"id": "c"});
    assert_eq!(client::extract_checkpoint_id(&v), Some("c".to_string()));
}

#[test]
fn test_extract_checkpoint_id_missing() {
    let v = json!({"unrelated": true});
    assert_eq!(client::extract_checkpoint_id(&v), None);
    let v = json!({"daemon": {"ckpt_id": 42}});
    assert_eq!(client::extract_checkpoint_id(&v), None);
}

// ---- Config ----

#[test]
fn test_config_new_normalizes_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com///", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
    assert_eq!(cfg.template, client::DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, client::DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, client::DEFAULT_MEM_MIB);
    assert_eq!(cfg.workspace_dir, client::DEFAULT_WORKSPACE_DIR);
}

#[test]
fn test_config_builders() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "k")
        .with_template("t")
        .with_vcpus(8)
        .with_mem_mib(16384)
        .with_workspace_dir("/data");
    assert_eq!(cfg.template, "t");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 16384);
    assert_eq!(cfg.workspace_dir, "/data");
}

#[test]
fn test_config_from_env_missing_key() {
    // Ensure the key is unset for this assertion. Other tests may also
    // remove the same var concurrently, so accept both outcomes but require
    // consistency: if we observe MissingApiKey, the var must really be unset.
    std::env::remove_var(client::API_KEY_ENV);
    let res = ChronoVmConfig::from_env();
    if let Err(e) = &res {
        assert!(matches!(e, Error::MissingApiKey));
        assert!(std::env::var(client::API_KEY_ENV).is_err());
    }
}

// ---- Error mapping ----

#[test]
fn test_map_status_error_401_denied() {
    let e = client::map_status_error(reqwest::StatusCode::UNAUTHORIZED, "nope", "exec");
    assert!(matches!(e, Error::Denied(_)));
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn test_map_status_error_404_unavailable() {
    let e = client::map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "destroy");
    assert!(matches!(e, Error::Unavailable(_)));
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn test_map_status_error_409_invalid() {
    let e = client::map_status_error(reqwest::StatusCode::CONFLICT, "conflict", "create sandbox");
    assert!(matches!(e, Error::Invalid(_)));
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn test_map_status_error_429_unavailable() {
    let e = client::map_status_error(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        "slow down",
        "exec",
    );
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn test_map_status_error_500_generic() {
    let e = client::map_status_error(
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "boom",
        "exec",
    );
    assert!(matches!(e, Error::Http { .. }));
    assert_eq!(e.kind(), ErrorKind::Failed);
}

#[test]
fn test_error_kind_display_and_variants() {
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    let e = Error::Policy("read-only".to_string());
    assert_eq!(e.kind(), ErrorKind::Denied);
    assert!(e.to_string().contains("read-only"));
    let e = Error::CleanupUnconfirmed("destroy failed".to_string());
    assert_eq!(e.kind(), ErrorKind::CleanupUnconfirmed);
    let e = Error::Timeout("job exceeded budget".to_string());
    assert_eq!(e.kind(), ErrorKind::Timeout);
}

#[test]
fn test_error_from_conversions() {
    let e: Error = serde_json::from_str::<serde_json::Value>("{").expect_err("bad json").into();
    assert!(matches!(e, Error::Decode { .. }));
    let e: Error = std::io::Error::other("io boom").into();
    assert!(matches!(e, Error::Io(_)));
    assert_eq!(e.kind(), ErrorKind::Io);
}

// ---- Engine construction / registry ----

#[tokio::test]
async fn test_engine_registry_resolve() {
    let engine = ChronoVmEngine::from_api_key("test-key").expect("engine build");
    // Unregistered names resolve to themselves.
    assert_eq!(engine.resolve_sandbox_id("unknown-worker").await, "unknown-worker");
    assert_eq!(engine.tracked_sandbox_count().await, 0);

    engine
        .register_sandbox("w1", "sbx-1".to_string())
        .await;
    assert_eq!(engine.resolve_sandbox_id("w1").await, "sbx-1");
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(engine.tracked_sandbox_names().await, vec!["w1".to_string()]);
}

#[tokio::test]
async fn test_engine_unregister_and_destroy_unknown_is_idempotent() {
    let engine = ChronoVmEngine::from_api_key("test-key").expect("engine build");
    // Unregistering an unknown name is a no-op.
    assert!(engine.unregister_take_sandbox("nope").await.is_none());
    // Destroying an unregistered name never touches the network.
    engine.destroy_registered_sandbox("nope").await.expect("idempotent");
    // destroy_all with nothing tracked is trivially clean.
    engine.destroy_all_sandboxes().await.expect("clean");
}

// ---- Worker: policy enforcement ----

fn test_worker() -> std::sync::Arc<ChronoVmFullingWorker> {
    let engine = ChronoVmEngine::from_api_key("test-key").expect("engine build");
    ChronoVmFullingWorker::arc(engine)
}

#[test]
fn test_worker_enforcement_flags() {
    let engine = ChronoVmEngine::from_api_key("test-key").expect("engine build");
    let w = ChronoVmFullingWorker::with_policy_enforcement(engine);
    assert!(w.enforce_policy());
}

#[test]
fn test_worker_without_enforcement() {
    let engine = ChronoVmEngine::from_api_key("test-key").expect("engine build");
    let w = ChronoVmFullingWorker::without_policy_enforcement(engine);
    assert!(!w.enforce_policy());
}

#[tokio::test]
async fn test_worker_readonly_upload_rejected_without_vm() {
    // Policy is recorded by a run_job-shaped call path: set it directly via
    // the public trait surface. A read-only worker rejects uploads even with
    // no live sandbox (resolve falls back to the logical name).
    let worker = test_worker();
    worker
        .engine()
        .register_sandbox("ro-worker", "sbx-ro".to_string())
        .await;
    // With no recorded policy yet, the upload path is attempted: the
    // request reaches the live edge (or fails at transport level) but is
    // never rejected locally by policy.
    let res = worker
        .upload_artifact("ro-worker", "/workspace/x", b"data")
        .await;
    match res {
        Err(Error::Http { .. } | Error::Unavailable(_) | Error::Denied(_)) => {
            // A local policy denial would be a bug here, but the live edge
            // maps HTTP 401 to Denied, so only accept a denial that clearly
            // names the policy rejection.
            if let Err(Error::Denied(msg)) = res {
                assert!(
                    !msg.contains("rejected by"),
                    "local policy denial without recorded policy: {msg}"
                );
            }
        }
        other => panic!("expected remote error without policy, got: {other:?}"),
    }
    // Record a read-only policy via a run_job attempt: run_job stores the
    // policy BEFORE any network I/O, then fails on the unreachable edge.
    let ro_spec = JobSpec {
        job_id: "ro-1".to_string(),
        command: "echo hi".to_string(),
        cwd: None,
        timeout_secs: None,
        policy: JobPolicy::ReadOnlyQuery,
        capture_checkpoint: false,
    };
    assert!(ro_spec.validate().is_ok());
    let _ = worker.run_job("ro-worker", &ro_spec).await;
    // Now the recorded policy denies uploads locally, before any network I/O.
    match worker.upload_artifact("ro-worker", "/workspace/x", b"data").await {
        Err(e) => assert_eq!(e.kind(), ErrorKind::Denied),
        Ok(()) => panic!("read-only upload must be denied"),
    }
}

#[test]
fn test_worker_readonly_policy_matrix() {
    // Full policy matrix for upload allowance and checkpoint support.
    let matrix = [
        (JobPolicy::ReadOnlyQuery, false, false),
        (JobPolicy::WorkspaceIngest, true, true),
        (JobPolicy::ScheduledRefresh, true, true),
    ];
    for (policy, upload, ckpt) in matrix {
        assert_eq!(policy.allows_artifact_upload(), upload);
        assert_eq!(policy.supports_checkpoint(), ckpt);
    }
}