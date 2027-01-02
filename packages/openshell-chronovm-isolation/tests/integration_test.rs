//! Unit / mock tests for the OpenShell ChronoVM isolation backend.
//!
//! At least 35 tests covering: descriptor codec, identity validation (both
//! `new()` and serde), exec/file-I/O shell rendering, base64 leniency,
//! exit-code sentinel extraction, sandbox-id resolution precedence,
//! checkpoint-id extraction, config/env handling, error-kind mapping,
//! timeout-before-cd ordering, and mock-transport lifecycle checks that
//! never issue more HTTP requests than the test makes.

use std::collections::BTreeMap;

use openshell_chronovm_isolation::{
    BackendDescriptor, BackendError, BackendErrorKind, ChronoVmConfig, ChronoVmDescriptorPayload,
    ChronoVmIsolationBackend, CreateSandboxResponse, ExecOutcome, ExecSpec, IsolationBackend,
    ResolveError, ResolvedWorkloadIdentity, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};

// ---- helper builders ----

fn valid_identity() -> ResolvedWorkloadIdentity {
    ResolvedWorkloadIdentity::new(1000, 1000, vec![44, 44, 100], "test-source", "sha256:abc123")
        .expect("valid identity")
}

fn mock_backend() -> ChronoVmIsolationBackend {
    ChronoVmIsolationBackend::from_api_key("cvm_test_key")
        .expect("mock backend with api key must build")
}

fn descriptor_with(payload: &ChronoVmDescriptorPayload) -> BackendDescriptor {
    payload.to_descriptor()
}

// ---- error taxonomy & kind mapping ----

#[test]
fn backend_error_kind_mapping_matches_taxonomy() {
    assert_eq!(BackendError::Descriptor("x".into()).kind(), BackendErrorKind::Invalid);
    assert_eq!(BackendError::MissingApiKey.kind(), BackendErrorKind::Invalid);
    assert_eq!(BackendError::Denied("x".into()).kind(), BackendErrorKind::Denied);
    assert_eq!(BackendError::Unavailable("x".into()).kind(), BackendErrorKind::Unavailable);
    assert_eq!(BackendError::Unsupported("x".into()).kind(), BackendErrorKind::Unsupported);
    assert_eq!(BackendError::Attach("x".into()).kind(), BackendErrorKind::Failed);
    assert_eq!(BackendError::Confirm("x".into()).kind(), BackendErrorKind::Failed);
    assert_eq!(BackendError::Process("x".into()).kind(), BackendErrorKind::Failed);
    assert_eq!(
        BackendError::Remote { operation: "exec", message: "boom".into() }.kind(),
        BackendErrorKind::Failed
    );
    assert_eq!(BackendError::Terminated("x".into()).kind(), BackendErrorKind::Terminated);
}

#[test]
fn backend_error_display_messages_are_descriptive() {
    let e = BackendError::Descriptor("bad json".into());
    assert!(e.to_string().contains("bad json"));
    let e = BackendError::Process("exit 1".into());
    assert!(e.to_string().contains("exit 1"));
    let e = BackendError::MissingApiKey;
    assert!(e.to_string().contains("CHRONOVM_API_KEY"));
}

#[test]
fn resolve_error_variants_display() {
    assert_eq!(ResolveError::NotFound.to_string(), "descriptor not found");
    let e = ResolveError::Failed("nope".into());
    assert!(e.to_string().contains("nope"));
}

#[test]
fn backend_error_kind_display() {
    assert_eq!(BackendErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(BackendErrorKind::Denied.to_string(), "denied");
    assert_eq!(BackendErrorKind::Unavailable.to_string(), "unavailable");
    assert_eq!(BackendErrorKind::Unsupported.to_string(), "unsupported");
    assert_eq!(BackendErrorKind::Failed.to_string(), "failed");
    assert_eq!(BackendErrorKind::Terminated.to_string(), "terminated");
}

// ---- ResolvedWorkloadIdentity: new() validation ----

#[test]
fn identity_new_rejects_zero_uid() {
    let err = ResolvedWorkloadIdentity::new(0, 1000, vec![], "src", "digest").unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("uid"));
}

#[test]
fn identity_new_rejects_zero_gid() {
    let err = ResolvedWorkloadIdentity::new(1000, 0, vec![], "src", "digest").unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("gid"));
}

#[test]
fn identity_new_rejects_zero_supplementary_gid() {
    let err =
        ResolvedWorkloadIdentity::new(1000, 1000, vec![10, 0, 20], "src", "digest").unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("supplementary"));
}

#[test]
fn identity_new_rejects_empty_source() {
    let err = ResolvedWorkloadIdentity::new(1000, 1000, vec![], "   ", "digest").unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("source"));
}

#[test]
fn identity_new_rejects_empty_resource_digest() {
    let err = ResolvedWorkloadIdentity::new(1000, 1000, vec![], "src", "").unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("resource_digest"));
}

#[test]
fn identity_new_dedups_and_sorts_supplementary_gids() {
    let id = ResolvedWorkloadIdentity::new(1000, 1000, vec![50, 10, 50, 20, 10], "src", "digest")
        .expect("valid");
    assert_eq!(id.supplementary_gids, vec![10, 20, 50]);
}

#[test]
fn identity_new_accepts_valid_input_verbatim() {
    let id = ResolvedWorkloadIdentity::new(1001, 1001, vec![7], "src", "digest").expect("valid");
    assert_eq!(id.uid, 1001);
    assert_eq!(id.gid, 1001);
    assert_eq!(id.supplementary_gids, vec![7]);
}

// ---- ResolvedWorkloadIdentity: serde routes through TryFrom/new ----

#[test]
fn identity_serde_rejects_zero_uid_via_deserialization() {
    let json = r#"{"uid":0,"gid":1000,"supplementary_gids":[],"source":"s","resource_digest":"d"}"#;
    let err = serde_json::from_str::<ResolvedWorkloadIdentity>(json).unwrap_err();
    assert!(err.to_string().contains("uid"), "error was: {err}");
}

#[test]
fn identity_serde_rejects_zero_gid_via_deserialization() {
    let json = r#"{"uid":1000,"gid":0,"supplementary_gids":[],"source":"s","resource_digest":"d"}"#;
    let err = serde_json::from_str::<ResolvedWorkloadIdentity>(json).unwrap_err();
    assert!(err.to_string().contains("gid"), "error was: {err}");
}

#[test]
fn identity_serde_rejects_zero_in_supplementary_via_deserialization() {
    let json = r#"{"uid":1000,"gid":1000,"supplementary_gids":[0],"source":"s","resource_digest":"d"}"#;
    let err = serde_json::from_str::<ResolvedWorkloadIdentity>(json).unwrap_err();
    assert!(err.to_string().contains("supplementary"), "error was: {err}");
}

#[test]
fn identity_serde_rejects_empty_source_via_deserialization() {
    let json = r#"{"uid":1000,"gid":1000,"supplementary_gids":[],"source":"","resource_digest":"d"}"#;
    let err = serde_json::from_str::<ResolvedWorkloadIdentity>(json).unwrap_err();
    assert!(err.to_string().contains("source"), "error was: {err}");
}

#[test]
fn identity_serde_roundtrip_preserves_identity() {
    let id = valid_identity();
    let json = serde_json::to_string(&id).expect("serialize");
    let back: ResolvedWorkloadIdentity = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, id);
}

#[test]
fn identity_serde_deserializes_unsorted_gids_sorted() {
    // Deserialization routes through new(), so gids must be sorted+deduped
    // even when the wire order is scrambled.
    let json = r#"{"uid":1000,"gid":1000,"supplementary_gids":[30,10,30,20],"source":"s","resource_digest":"d"}"#;
    let id: ResolvedWorkloadIdentity = serde_json::from_str(json).expect("deserialize");
    assert_eq!(id.supplementary_gids, vec![10, 20, 30]);
}

// ---- descriptor payload codec ----

#[test]
fn descriptor_payload_json_roundtrip() {
    let payload = ChronoVmDescriptorPayload {
        template: Some("base".into()),
        vcpus: Some(4),
        mem_mib: Some(4096),
        uid: Some(1000),
        gid: Some(1000),
        supplementary_gids: Some(vec![44]),
        source: Some("s".into()),
        resource_digest: Some("d".into()),
    };
    let bytes = payload.to_payload_bytes().expect("encode");
    let decoded = ChronoVmDescriptorPayload::from_payload_bytes(&bytes).expect("decode");
    assert_eq!(decoded, payload);
}

#[test]
fn descriptor_payload_rejects_invalid_json() {
    let err = ChronoVmDescriptorPayload::from_payload_bytes(b"not json{").unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("JSON"));
}

#[test]
fn descriptor_payload_rejects_invalid_utf8() {
    let err = ChronoVmDescriptorPayload::from_payload_bytes(&[0xff, 0xfe, 0xfd]).unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("UTF-8"));
}

#[test]
fn descriptor_targets_chronovm_backend_name() {
    let payload = ChronoVmDescriptorPayload::default();
    let desc = payload.to_descriptor();
    assert_eq!(desc.backend_name, "chronovm");
}

#[test]
fn identity_descriptor_roundtrip_via_payload() {
    let id = valid_identity();
    let payload = ChronoVmDescriptorPayload::try_from(id.clone()).expect("try_from");
    let decoded =
        ResolvedWorkloadIdentity::from_descriptor_payload(&payload, 1000, 1000).expect("resolve");
    assert_eq!(decoded, id);
}

#[test]
fn identity_descriptor_requires_source_field() {
    let payload = ChronoVmDescriptorPayload {
        uid: Some(1000),
        gid: Some(1000),
        ..Default::default()
    };
    let err = ResolvedWorkloadIdentity::from_descriptor_payload(&payload, 1000, 1000).unwrap_err();
    assert!(err.to_string().contains("source"));
}

#[test]
fn identity_descriptor_requires_resource_digest_field() {
    let payload = ChronoVmDescriptorPayload {
        uid: Some(1000),
        gid: Some(1000),
        source: Some("s".into()),
        ..Default::default()
    };
    let err = ResolvedWorkloadIdentity::from_descriptor_payload(&payload, 1000, 1000).unwrap_err();
    assert!(err.to_string().contains("resource_digest"));
}

#[test]
fn identity_descriptor_applies_defaults_for_missing_uid_gid() {
    let payload = ChronoVmDescriptorPayload {
        source: Some("s".into()),
        resource_digest: Some("d".into()),
        ..Default::default()
    };
    let id =
        ResolvedWorkloadIdentity::from_descriptor_payload(&payload, 1000, 1000).expect("resolve");
    assert_eq!(id.uid, 1000);
    assert_eq!(id.gid, 1000);
}

// ---- attach validation (no HTTP request is made for these) ----

#[tokio::test]
async fn attach_rejects_wrong_backend_name() {
    let backend = mock_backend();
    let desc = BackendDescriptor::new("firecracker", b"{}");
    let err = backend.attach(&desc).await.unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("backend_name"));
}

#[tokio::test]
async fn attach_rejects_malformed_payload() {
    let backend = mock_backend();
    let desc = BackendDescriptor::new("chronovm", b"{oops");
    let err = backend.attach(&desc).await.unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("JSON"));
}

#[tokio::test]
async fn attach_rejects_zero_uid_descriptor_without_http_call() {
    // A zero-uid descriptor must fail validation BEFORE any create request.
    let backend = mock_backend();
    let payload = ChronoVmDescriptorPayload {
        uid: Some(0),
        gid: Some(1000),
        source: Some("s".into()),
        resource_digest: Some("d".into()),
        ..Default::default()
    };
    let err = backend.attach(&descriptor_with(&payload)).await.unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Invalid);
    assert!(err.to_string().contains("uid"));
}

// ---- resolve (default trait method, no HTTP) ----

#[tokio::test]
async fn resolve_returns_identity_for_valid_descriptor() {
    let backend = mock_backend();
    let payload = ChronoVmDescriptorPayload {
        uid: Some(1000),
        gid: Some(1000),
        supplementary_gids: Some(vec![44]),
        source: Some("s".into()),
        resource_digest: Some("d".into()),
        ..Default::default()
    };
    let id = backend.resolve(&descriptor_with(&payload)).await.expect("resolve");
    assert_eq!(id.uid, 1000);
    assert_eq!(id.supplementary_gids, vec![44]);
}

#[tokio::test]
async fn resolve_reports_failure_for_invalid_descriptor() {
    let backend = mock_backend();
    let payload = ChronoVmDescriptorPayload {
        uid: Some(0),
        gid: Some(1000),
        source: Some("s".into()),
        resource_digest: Some("d".into()),
        ..Default::default()
    };
    let err = backend.resolve(&descriptor_with(&payload)).await.unwrap_err();
    match err {
        ResolveError::Failed(msg) => assert!(msg.contains("uid")),
        other => panic!("expected Failed, got {other:?}"),
    }
}

// ---- exec / write / read against unattached identity (single error path) ----

#[tokio::test]
async fn exec_on_unattached_identity_errors_without_http_call() {
    let backend = mock_backend();
    let id = valid_identity();
    let spec = ExecSpec::from_argv(vec!["echo".into(), "hi".into()]);
    let err = backend.exec(&id, &spec).await.unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Failed);
    assert!(err.to_string().contains("no attachment"));
}

#[tokio::test]
async fn exec_rejects_empty_argv() {
    let backend = mock_backend();
    let id = valid_identity();
    let err = backend.exec(&id, &ExecSpec::default()).await.unwrap_err();
    assert!(err.to_string().contains("empty argv"));
}

#[tokio::test]
async fn write_file_on_unattached_identity_errors_without_http_call() {
    let backend = mock_backend();
    let id = valid_identity();
    let err = backend.write_file(&id, "/tmp/x", "data").await.unwrap_err();
    assert!(err.to_string().contains("no attachment"));
}

#[tokio::test]
async fn read_file_on_unattached_identity_errors_without_http_call() {
    let backend = mock_backend();
    let id = valid_identity();
    let err = backend.read_file(&id, "/tmp/x").await.unwrap_err();
    assert!(err.to_string().contains("no attachment"));
}

#[tokio::test]
async fn confirm_ready_on_unattached_identity_errors_without_http_call() {
    let backend = mock_backend();
    let id = valid_identity();
    let err = backend.confirm_ready(&id).await.unwrap_err();
    assert!(err.to_string().contains("no attachment"));
}

#[tokio::test]
async fn terminate_on_unattached_identity_is_idempotent_ok() {
    let backend = mock_backend();
    let id = valid_identity();
    backend.terminate(&id).await.expect("idempotent terminate");
}

#[tokio::test]
async fn checkpoint_boundary_on_unattached_identity_errors() {
    let backend = mock_backend();
    let id = valid_identity();
    let err = backend.checkpoint_boundary(&id).await.unwrap_err();
    assert!(err.to_string().contains("no attachment"));
}

#[tokio::test]
async fn sleep_and_wake_boundaries_on_unattached_identity_error() {
    let backend = mock_backend();
    let id = valid_identity();
    assert!(backend.sleep_boundary(&id).await.is_err());
    assert!(backend.wake_boundary(&id).await.is_err());
}

// ---- config ----

#[test]
fn config_new_normalizes_trailing_slash_and_fills_defaults() {
    let cfg = ChronoVmConfig::new("https://chronovm.com/", "key");
    assert_eq!(cfg.base_url, "https://chronovm.com");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
}

#[test]
fn config_builders_override_fields() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "key")
        .with_template("base")
        .with_vcpus(4)
        .with_mem_mib(8192);
    assert_eq!(cfg.template, "base");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 8192);
}

#[test]
fn config_from_env_missing_key_is_invalid_error() {
    // The test harness controls the env: unset key -> MissingApiKey.
    if std::env::var("CHRONOVM_API_KEY").is_err() {
        let err = ChronoVmConfig::from_env().unwrap_err();
        assert_eq!(err.kind(), BackendErrorKind::Invalid);
        assert!(err.to_string().contains("CHRONOVM_API_KEY"));
    }
}

#[test]
fn backend_from_env_without_key_fails_cleanly() {
    if std::env::var("CHRONOVM_API_KEY").is_err() {
        let err = match ChronoVmIsolationBackend::from_env() {
            Ok(_) => panic!("expected from_env to fail without CHRONOVM_API_KEY"),
            Err(e) => e,
        };
        assert!(err.to_string().contains("CHRONOVM_API_KEY"));
    }
}

// ---- sandbox id resolution precedence ----

#[test]
fn sandbox_id_prefers_top_level_vm_id_over_daemon() {
    let json = r#"{"vm_id":"sbx-public","daemon":{"vm_id":"tenant-prefixed"}}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(
        resp.resolved_sandbox_id(),
        Some("sbx-public".to_string()),
        "top-level vm_id must win over daemon.vm_id"
    );
}

#[test]
fn sandbox_id_falls_back_through_sandbox_id_then_id() {
    let json = r#"{"sandbox_id":"sbx-alt"}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-alt".to_string()));

    let json = r#"{"id":"sbx-third"}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-third".to_string()));
}

#[test]
fn sandbox_id_uses_daemon_only_as_last_resort() {
    let json = r#"{"daemon":{"vm_id":"sbx-d","sandbox_id":"sbx-d2"}}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), Some("sbx-d".to_string()));
}

#[test]
fn sandbox_id_missing_returns_none() {
    let json = r#"{"unrelated":true}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), None);
}

#[test]
fn sandbox_id_empty_string_is_rejected() {
    let json = r#"{"vm_id":""}"#;
    let resp: CreateSandboxResponse = serde_json::from_str(json).expect("decode");
    assert_eq!(resp.resolved_sandbox_id(), None);
}

// ---- exec sentinel / exit-code extraction ----

#[test]
fn extract_exit_code_strips_sentinels_and_parses_code() {
    let raw = "hello\nworld\n__OPENSHELL_CVM_EXIT__:7\n";
    let (clean, code) = openshell_chronovm_isolation::client::extract_exit_code(raw);
    assert_eq!(code, 7);
    assert_eq!(clean, "hello\nworld\n");
}

#[test]
fn extract_exit_code_adapter_sentinel_beats_cmd_done() {
    let raw = "__CMD_DONE__:1\n__OPENSHELL_CVM_EXIT__:3\n";
    let (_, code) = openshell_chronovm_isolation::client::extract_exit_code(raw);
    assert_eq!(code, 3);
}

#[test]
fn extract_exit_code_cmd_done_fallback_when_no_adapter_sentinel() {
    let raw = "output\n__CMD_DONE__:5\n";
    let (clean, code) = openshell_chronovm_isolation::client::extract_exit_code(raw);
    assert_eq!(code, 5);
    assert_eq!(clean, "output\n");
}

#[test]
fn extract_exit_code_missing_sentinel_defaults_zero() {
    let (clean, code) = openshell_chronovm_isolation::client::extract_exit_code("plain output\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "plain output\n");
}

#[test]
fn wrapped_command_uses_percent_s_format_not_literal_rc() {
    let wrapped = openshell_chronovm_isolation::client::build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX), "missing sentinel: {wrapped}");
    // `%s` must be present, and `$__rc` must NOT sit inside single quotes.
    assert!(wrapped.contains("%s"), "missing %s format: {wrapped}");
    assert!(
        !wrapped.contains("'%s'".to_string().as_str()) || wrapped.contains("\"$__rc\""),
        "rc must be an argv, not interpolated: {wrapped}"
    );
    assert!(wrapped.contains("\"$__rc\""), "rc not passed as argument: {wrapped}");
    // The literal `$__rc` inside single quotes would be the bug:
    assert!(
        !wrapped.contains("'$__rc'"),
        "rc must not be single-quoted: {wrapped}"
    );
}

#[test]
fn timeout_prefix_comes_before_cd() {
    let cmd = openshell_chronovm_isolation::client::build_command_with_timeout(
        "make test",
        Some("/work"),
        Some(60),
    );
    let timeout_pos = cmd.find("timeout 60 sh -c ").expect("timeout sh -c prefix");
    let cd_pos = cmd.find("cd ").expect("cd prefix");
    assert!(timeout_pos < cd_pos, "timeout must precede cd: {cmd}");
    assert!(cmd.contains("/work") && cmd.contains("&& make test"), "cmd: {cmd}");
}

#[test]
fn zero_timeout_secs_is_omitted() {
    let cmd = openshell_chronovm_isolation::client::build_command_with_timeout(
        "true", None, Some(0),
    );
    assert_eq!(cmd, "true");
}

// ---- shell quoting ----

#[test]
fn shell_quote_handles_embedded_single_quotes() {
    let quoted = openshell_chronovm_isolation::client::shell_quote("it's");
    assert_eq!(quoted, "'it'\\''s'");
}

#[test]
fn shell_quote_wraps_plain_values() {
    assert_eq!(openshell_chronovm_isolation::client::shell_quote("abc"), "'abc'");
}

// ---- base64 file I/O round-trip ----

#[test]
fn base64_roundtrip_lossless_for_binary_payload() {
    let bytes: Vec<u8> = (0u32..=255).map(|b| b as u8).collect();
    let encoded = openshell_chronovm_isolation::client::encode_base64(&bytes);
    let decoded =
        openshell_chronovm_isolation::client::decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, bytes);
}

#[test]
fn base64_decode_strips_all_ascii_whitespace() {
    // Linux `base64` wraps at 76 columns; the decoder must tolerate that.
    let decoded =
        openshell_chronovm_isolation::client::decode_base64_lenient("aGVsbG8gd29ybGQ=").expect("decode");
    assert_eq!(String::from_utf8_lossy(&decoded), "hello world");
    // Every ASCII whitespace kind must be stripped before decoding: the
    // input is one unbroken base64 stream split across lines, exactly like
    // Linux `base64`'s 76-column wrapping. (Rust's `is_ascii_whitespace`
    // covers space, \t, \n, \r, \x0c — vertical tab \x0b is NOT included.)
    let wrapped = "aGVsbG8g\n\r\td29y\tbGQ=\x0c\x20";
    let decoded = openshell_chronovm_isolation::client::decode_base64_lenient(wrapped)
        .expect("decode whitespace-wrapped base64");
    assert_eq!(String::from_utf8_lossy(&decoded), "hello world");
}

#[test]
fn base64_decode_empty_payload_is_empty_bytes() {
    let decoded = openshell_chronovm_isolation::client::decode_base64_lenient("  \n ").expect("ok");
    assert!(decoded.is_empty());
}

#[test]
fn base64_decode_invalid_payload_is_none() {
    assert!(openshell_chronovm_isolation::client::decode_base64_lenient("!!!not base64!!!").is_none());
}

#[test]
fn write_file_script_creates_parent_dir_and_decodes() {
    let script = openshell_chronovm_isolation::client::build_write_file_script("/work/a/b.txt", "ZGF0YQ==");
    assert!(script.contains("mkdir -p \"$(dirname '/work/a/b.txt')\""));
    assert!(script.contains("base64 -d > '/work/a/b.txt'"));
    assert!(script.contains("'ZGF0YQ=='"));
}

#[test]
fn read_file_script_base64_encodes_target() {
    let script = openshell_chronovm_isolation::client::build_read_file_script("/work/x");
    assert_eq!(script, "base64 '/work/x'");
}

// ---- exec spec rendering ----

#[test]
fn exec_spec_renders_sorted_exports_then_timeout_then_cd() {
    let mut env = BTreeMap::new();
    env.insert("ZED".to_string(), "1".to_string());
    env.insert("ALPHA".to_string(), "two".to_string());
    let spec = ExecSpec {
        argv: vec!["run".into(), "with args".into()],
        cwd: Some("/work".into()),
        env,
        timeout_secs: Some(30),
    };
    let cmd = spec.render_command();
    // env exports come first, in sorted (BTreeMap) order
    let alpha = cmd.find("export 'ALPHA'='two'").expect("alpha export");
    let zed = cmd.find("export 'ZED'='1'").expect("zed export");
    assert!(alpha < zed, "exports must be sorted: {cmd}");
    // timeout before cd
    let timeout = cmd.find("timeout 30 ").expect("timeout");
    let cd = cmd.find("cd '/work' && ").expect("cd");
    assert!(timeout < cd, "timeout must precede cd: {cmd}");
    // argv quoted
    assert!(cmd.contains("'run' 'with args'"), "argv must be quoted: {cmd}");
}

#[test]
fn exec_spec_from_argv_is_empty_when_no_argv() {
    assert!(ExecSpec::default().is_empty());
    assert!(!ExecSpec::from_argv(vec!["ls".into()]).is_empty());
}

// ---- exec outcome defaults ----

#[test]
fn exec_outcome_default_is_zero_exit() {
    let out = ExecOutcome::default();
    assert_eq!(out.exit_code, 0);
    assert!(out.stdout.is_empty());
    assert!(out.stderr.is_empty());
}

// ---- checkpoint id extraction ----

#[test]
fn checkpoint_id_prefers_daemon_ckpt_id() {
    let resp = serde_json::json!({"daemon": {"ckpt_id": "ckpt-1"}});
    assert_eq!(
        openshell_chronovm_isolation::client::extract_checkpoint_id(&resp),
        Some("ckpt-1".to_string())
    );
}

#[test]
fn checkpoint_id_falls_back_to_top_level() {
    let resp = serde_json::json!({"ckpt_id": "ckpt-2"});
    assert_eq!(
        openshell_chronovm_isolation::client::extract_checkpoint_id(&resp),
        Some("ckpt-2".to_string())
    );
    let resp = serde_json::json!({"id": "ckpt-3"});
    assert_eq!(
        openshell_chronovm_isolation::client::extract_checkpoint_id(&resp),
        Some("ckpt-3".to_string())
    );
}

#[test]
fn checkpoint_id_missing_returns_none() {
    let resp = serde_json::json!({"status": "ok"});
    assert_eq!(openshell_chronovm_isolation::client::extract_checkpoint_id(&resp), None);
}

// ---- identity env prefix ----

#[test]
fn identity_env_prefix_exports_uid_gid_and_gids() {
    let id = valid_identity();
    let prefix = id.env_prefix();
    assert!(prefix.contains("__OPENSHELL_UID='1000'"));
    assert!(prefix.contains("__OPENSHELL_GID='1000'"));
    // gids are sorted+deduped by new(), so [44,44,100] renders as '44,100'
    assert!(
        prefix.contains("__OPENSHELL_SUPPLEMENTARY_GIDS='44,100'"),
        "prefix was: {prefix}"
    );
    assert!(prefix.ends_with("&& "));
}

// ---- backend construction ----

#[test]
fn backend_from_api_key_sets_expected_config() {
    let backend = mock_backend();
    assert_eq!(backend.config().api_key, "cvm_test_key");
    assert_eq!(backend.config().base_url, DEFAULT_BASE_URL);
    assert_eq!(backend.backend_name(), "chronovm");
}

#[test]
fn descriptor_for_identity_roundtrips() {
    let id = valid_identity();
    let desc = ChronoVmIsolationBackend::descriptor_for(&id);
    let payload = desc.chronovm_payload().expect("decode");
    let back = ResolvedWorkloadIdentity::from_descriptor_payload(&payload, 1000, 1000)
        .expect("resolve");
    assert_eq!(back, id);
}
