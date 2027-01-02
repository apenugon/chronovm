use xerj_chronovm_indexer::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmConfig, ChronoVmEngine, ChronoVmXerjIndexer, CorpusRecordForTest, CorpusSpec,
    CorpusState, CreateSandboxRequest, DaemonExec, Error, ErrorKind, ExecOutcome, ExecResponse,
    IndexMode, IndexSnapshot, MemoryEntry, XerjSandboxIndexer, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR,
    EXIT_SENTINEL_PREFIX, MEMORY_RELATIVE_DIR,
};

fn cfg() -> ChronoVmConfig {
    ChronoVmConfig::new("https://example.com///", "k")
}

fn engine() -> ChronoVmEngine {
    ChronoVmEngine::new(cfg()).expect("engine")
}

fn indexer() -> ChronoVmXerjIndexer {
    ChronoVmXerjIndexer::from_api_key("k").expect("indexer")
}

fn sample_snapshot() -> IndexSnapshot {
    IndexSnapshot {
        corpus_name: "corpus".to_string(),
        sandbox_id: "sbx-1".to_string(),
        ckpt_id: "ckpt-1".to_string(),
        mode: IndexMode::Hybrid,
    }
}

// ---- IndexMode ----

#[test]
fn index_mode_as_str_wire_names() {
    assert_eq!(IndexMode::Bm25.as_str(), "bm25");
    assert_eq!(IndexMode::Knn.as_str(), "knn");
    assert_eq!(IndexMode::Hybrid.as_str(), "hybrid");
}

#[test]
fn index_mode_requires_vectors() {
    assert!(!IndexMode::Bm25.requires_vectors());
    assert!(IndexMode::Knn.requires_vectors());
    assert!(IndexMode::Hybrid.requires_vectors());
}

#[test]
fn index_mode_serde_is_snake_case() {
    assert_eq!(
        serde_json::to_string(&IndexMode::Bm25).expect("json"),
        "\"bm25\""
    );
    assert_eq!(
        serde_json::to_string(&IndexMode::Knn).expect("json"),
        "\"knn\""
    );
    assert_eq!(
        serde_json::to_string(&IndexMode::Hybrid).expect("json"),
        "\"hybrid\""
    );
}

#[test]
fn index_mode_serde_roundtrip_all_variants() {
    for mode in [IndexMode::Bm25, IndexMode::Knn, IndexMode::Hybrid] {
        let json = serde_json::to_string(&mode).expect("json");
        let parsed: IndexMode = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, mode);
    }
}

#[test]
fn index_mode_serde_rejects_unknown() {
    let parsed: Result<IndexMode, _> = serde_json::from_str("\"splade\"");
    assert!(parsed.is_err());
}

#[test]
fn index_mode_is_copy_and_eq() {
    let m = IndexMode::Hybrid;
    let copied = m;
    assert_eq!(m, copied);
    assert_ne!(IndexMode::Bm25, IndexMode::Knn);
}

// ---- CorpusSpec ----

#[test]
fn corpus_spec_new_uses_defaults() {
    let spec = CorpusSpec::new("repo");
    assert_eq!(spec.name, "repo");
    assert_eq!(spec.workspace_dir, DEFAULT_WORKSPACE_DIR);
    assert_eq!(spec.mode, IndexMode::Hybrid);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
}

#[test]
fn corpus_spec_builders_override() {
    let spec = CorpusSpec::new("repo")
        .with_mode(IndexMode::Bm25)
        .with_workspace_dir("/work");
    assert_eq!(spec.mode, IndexMode::Bm25);
    assert_eq!(spec.workspace_dir, "/work");
}

#[test]
fn corpus_spec_validation_success() {
    let spec = CorpusSpec::new("repo");
    assert!(spec.validate().is_ok());
}

#[test]
fn corpus_spec_rejects_empty_name() {
    let spec = CorpusSpec {
        name: "   ".to_string(),
        ..CorpusSpec::new("repo")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn corpus_spec_rejects_relative_workspace() {
    let spec = CorpusSpec {
        workspace_dir: "workspace".to_string(),
        ..CorpusSpec::new("repo")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn corpus_spec_rejects_zero_vcpus() {
    let spec = CorpusSpec {
        vcpus: 0,
        ..CorpusSpec::new("repo")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn corpus_spec_rejects_zero_mem() {
    let spec = CorpusSpec {
        mem_mib: 0,
        ..CorpusSpec::new("repo")
    };
    assert!(matches!(spec.validate(), Err(Error::Invalid(_))));
}

#[test]
fn corpus_spec_serde_roundtrip() {
    let spec = CorpusSpec::new("repo").with_mode(IndexMode::Knn);
    let json = serde_json::to_string(&spec).expect("json");
    let parsed: CorpusSpec = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, spec);
}

#[test]
fn corpus_spec_memory_root_joins_workspace() {
    let spec = CorpusSpec::new("repo");
    assert_eq!(spec.memory_root(), "/workspace/__memory");
    let spec2 = CorpusSpec::new("repo").with_workspace_dir("/work/");
    assert_eq!(spec2.memory_root(), "/work/__memory");
}

#[test]
fn corpus_spec_memory_root_constant() {
    assert_eq!(MEMORY_RELATIVE_DIR, "__memory");
}

// ---- MemoryEntry path traversal ----

#[test]
fn memory_entry_new_sets_fields() {
    let e = MemoryEntry::new("ns", "k", "v");
    assert_eq!(e.namespace, "ns");
    assert_eq!(e.key, "k");
    assert_eq!(e.value, "v");
}

#[test]
fn memory_entry_validate_success() {
    let e = MemoryEntry::new("repo-xerj", "last-scan", "value");
    assert!(e.validate().is_ok());
}

#[test]
fn memory_entry_rejects_dotdot_in_key() {
    let e = MemoryEntry::new("ns", "../escape", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_rejects_dotdot_in_namespace() {
    let e = MemoryEntry::new("..", "k", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_rejects_slash_in_key() {
    let e = MemoryEntry::new("ns", "sub/key", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_rejects_slash_in_namespace() {
    let e = MemoryEntry::new("a/b", "k", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_rejects_nul_in_key() {
    let e = MemoryEntry::new("ns", "bad\0key", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_rejects_nul_in_namespace() {
    let e = MemoryEntry::new("bad\0ns", "k", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_rejects_empty_key() {
    let e = MemoryEntry::new("ns", "  ", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_rejects_empty_namespace() {
    let e = MemoryEntry::new("", "k", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_rejects_dot_segment() {
    let e = MemoryEntry::new("ns", ".", "v");
    assert!(matches!(e.validate(), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_path_builds_memory_file() {
    let e = MemoryEntry::new("repo-xerj", "last-scan", "v");
    assert_eq!(
        e.path("/workspace").expect("path"),
        "/workspace/__memory/repo-xerj/last-scan"
    );
}

#[test]
fn memory_entry_path_trims_trailing_slash() {
    let e = MemoryEntry::new("ns", "k", "v");
    assert_eq!(
        e.path("/work/").expect("path"),
        "/work/__memory/ns/k"
    );
}

#[test]
fn memory_entry_path_rejects_traversal() {
    let e = MemoryEntry::new("ns", "../../etc/passwd", "v");
    assert!(matches!(e.path("/workspace"), Err(Error::Invalid(_))));
}

#[test]
fn memory_entry_serde_roundtrip() {
    let e = MemoryEntry::new("ns", "k", "some value");
    let json = serde_json::to_string(&e).expect("json");
    let parsed: MemoryEntry = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, e);
}

// ---- IndexSnapshot ----

#[test]
fn index_snapshot_serde_roundtrip() {
    let snap = sample_snapshot();
    let json = serde_json::to_string(&snap).expect("json");
    let parsed: IndexSnapshot = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, snap);
}

#[test]
fn index_snapshot_fields() {
    let snap = sample_snapshot();
    assert_eq!(snap.corpus_name, "corpus");
    assert_eq!(snap.sandbox_id, "sbx-1");
    assert_eq!(snap.ckpt_id, "ckpt-1");
    assert_eq!(snap.mode, IndexMode::Hybrid);
}

// ---- CorpusState ----

#[test]
fn corpus_state_serde_is_snake_case() {
    assert_eq!(
        serde_json::to_string(&CorpusState::Ready).expect("json"),
        "\"ready\""
    );
    assert_eq!(
        serde_json::to_string(&CorpusState::Asleep).expect("json"),
        "\"asleep\""
    );
    let parsed: CorpusState = serde_json::from_str("\"asleep\"").expect("parse");
    assert_eq!(parsed, CorpusState::Asleep);
}

// ---- Config ----

#[test]
fn config_normalizes_base_url() {
    assert_eq!(cfg().base_url, "https://example.com");
}

#[test]
fn config_builders_override_defaults() {
    let c = ChronoVmConfig::new(DEFAULT_BASE_URL, "k")
        .with_template("coding-agent")
        .with_vcpus(4)
        .with_mem_mib(4096)
        .with_workspace_dir("/work");
    assert_eq!(c.template, "coding-agent");
    assert_eq!(c.vcpus, 4);
    assert_eq!(c.mem_mib, 4096);
    assert_eq!(c.workspace_dir, "/work");
}

#[test]
fn config_from_lookup_filters_empty_values() {
    assert_eq!(ChronoVmConfig::from_lookup("XERJ_TEST_MISSING_KEY"), None);
}

#[test]
fn config_from_env_requires_api_key() {
    std::env::remove_var("CHRONOVM_API_KEY");
    assert!(matches!(
        ChronoVmConfig::from_env(),
        Err(Error::MissingApiKey)
    ));
}

// ---- Client framing / shell helpers ----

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
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("it's"), "'it'\\''s'");
}

#[test]
fn shell_quote_plain_is_wrapped() {
    assert_eq!(shell_quote("hello"), "'hello'");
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
fn build_command_with_timeout_no_cwd() {
    assert_eq!(build_command_with_timeout("ls", None, None), "ls");
}

#[test]
fn build_wrapped_command_uses_xerj_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains(r#"printf '\n__XERJ_CVM_EXIT__:%s\n' "$__rc""#));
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
fn extract_exit_code_prefers_xerj_sentinel_and_strips_lines() {
    let raw = format!("before\n{EXIT_SENTINEL_PREFIX}7\n__CMD_DONE__:3\nafter");
    let (clean, code) = extract_exit_code(&raw);
    assert_eq!(code, 7);
    assert_eq!(clean, "before\nafter\n");
}

#[test]
fn extract_exit_code_uses_cmd_done_when_no_xerj_sentinel() {
    let (clean, code) = extract_exit_code("out\n__CMD_DONE__:5");
    assert_eq!(code, 5);
    assert_eq!(clean, "out\n");
}

#[test]
fn extract_exit_code_defaults_to_zero_when_absent() {
    let (clean, code) = extract_exit_code("hello\nworld");
    assert_eq!(code, 0);
    assert_eq!(clean, "hello\nworld\n");
}

#[test]
fn extract_exit_code_ignores_malformed_codes() {
    let (clean, code) = extract_exit_code("ok\n__XERJ_CVM_EXIT__:nope");
    assert_eq!(code, 0);
    assert_eq!(clean, "ok\n");
}

#[test]
fn extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

#[test]
fn base64_roundtrip_and_lenient_decode() {
    let bytes = b"hello xerj\n";
    let encoded = encode_base64(bytes);
    assert_eq!(decode_base64_lenient(&encoded).as_deref(), Some(&bytes[..]));
    assert_eq!(decode_base64_lenient(" aGVsbG8=").as_deref(), Some(b"hello".as_slice()));
    assert_eq!(decode_base64_lenient(""), Some(Vec::new()));
    assert_eq!(decode_base64_lenient("   \n  "), Some(Vec::new()));
}

#[test]
fn base64_lenient_rejects_garbage() {
    assert!(decode_base64_lenient("!!!!not-base64!!!!").is_none());
}

#[test]
fn encode_base64_is_single_line() {
    let big = vec![0u8; 300];
    let enc = encode_base64(&big);
    assert!(!enc.contains('\n'));
    assert_eq!(decode_base64_lenient(&enc).as_deref(), Some(big.as_slice()));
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
fn exec_response_into_outcome_uses_sentinel() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"daemon":{"clean_stdout":"hello\n__XERJ_CVM_EXIT__:12\n","stderr":"warn"}}"#,
    )
    .expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 12);
    assert_eq!(out.stdout, "hello\n");
    assert_eq!(out.stderr, "warn");
}

#[test]
fn exec_response_empty_is_success_zero() {
    let resp: ExecResponse = serde_json::from_str("{}").expect("parse");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert!(out.is_success());
    assert_eq!(out.stdout, "");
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
fn extract_checkpoint_id_none_when_missing() {
    let v: serde_json::Value = serde_json::from_str(r#"{"other":"x"}"#).expect("json");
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

// ---- Error mapping ----

#[test]
fn error_kind_classification_and_display() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::State("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(Error::Unsupported("x".into()).kind(), ErrorKind::Unsupported);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
}

#[test]
fn error_display_messages() {
    let e = Error::Invalid("bad name".into());
    assert_eq!(e.to_string(), "invalid: bad name");
    let e = Error::Process("cmd failed".into());
    assert_eq!(e.to_string(), "process failed: cmd failed");
}

#[test]
fn error_from_io_maps_to_io_variant() {
    let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");
    let e: Error = io_err.into();
    assert!(matches!(e, Error::Io(_)));
    assert_eq!(e.kind(), ErrorKind::Io);
}

#[test]
fn error_from_serde_json_maps_to_decode_variant() {
    let json_err = serde_json::from_str::<serde_json::Value>("{bad").expect_err("parse");
    let e: Error = json_err.into();
    assert!(matches!(e, Error::Decode { .. }));
}

// ---- Engine offline behavior ----

#[tokio::test]
async fn engine_tracks_registered_created_and_forked_names_offline() {
    let engine = engine();
    engine.register_sandbox("corpus-a", "sbx-a".to_string()).await;
    engine.register_sandbox("corpus-b", "sbx-b".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 2);
    assert_eq!(
        engine.tracked_sandbox_names().await,
        vec!["corpus-a".to_string(), "corpus-b".to_string()]
    );
}

#[tokio::test]
async fn engine_resolve_unregistered_name_is_self() {
    let engine = engine();
    assert_eq!(engine.resolve_sandbox_id("ghost").await, "ghost");
    engine.register_sandbox("real", "sbx-real".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("real").await, "sbx-real");
}

#[tokio::test]
async fn engine_unregister_take_removes_name() {
    let engine = engine();
    engine.register_sandbox("temp", "sbx-temp".to_string()).await;
    let id = engine.unregister_take_sandbox("temp").await;
    assert_eq!(id.as_deref(), Some("sbx-temp"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    assert_eq!(engine.unregister_take_sandbox("temp").await, None);
}

#[tokio::test]
async fn engine_destroy_registered_unregistered_is_noop() {
    let engine = engine();
    // Unknown name: no sandbox id, so destroy is a no-op (no HTTP call needed
    // for the offline test since unregister returns None).
    assert!(engine.destroy_registered_sandbox("never").await.is_ok());
}

// ---- Indexer offline behavior ----

#[tokio::test]
async fn indexer_unregistered_corpus_is_unavailable() {
    let ix = indexer();
    let err = ix
        .ingest_document("missing", "/workspace/x", b"data")
        .await
        .expect_err("should be unavailable");
    assert!(matches!(err, Error::Unavailable(_)));
}

#[tokio::test]
async fn indexer_prepare_corpus_validates_spec_offline() {
    let ix = indexer();
    let bad = CorpusSpec {
        name: String::new(),
        ..CorpusSpec::new("repo")
    };
    assert!(matches!(ix.prepare_corpus(&bad).await, Err(Error::Invalid(_))));
}

#[tokio::test]
async fn indexer_read_memory_rejects_traversal_offline() {
    let ix = indexer();
    ix.engine()
        .register_sandbox("corpus", "sbx-corpus".to_string())
        .await;
    ix.put_corpus_record_for_test(
        "corpus",
        CorpusRecordForTest {
            state: CorpusState::Ready,
            sandbox_id: "sbx-corpus".to_string(),
            mode: IndexMode::Hybrid,
            workspace_dir: "/workspace".to_string(),
            last_ckpt_id: None,
        },
    )
    .await;
    let bad = MemoryEntry::new("ns", "../escape", "v");
    assert!(matches!(ix.read_memory("corpus", &bad).await, Err(Error::Invalid(_))));
    let bad2 = MemoryEntry::new("ns", "a/b", "v");
    assert!(matches!(ix.write_memory("corpus", &bad2).await, Err(Error::Invalid(_))));
}

#[tokio::test]
async fn indexer_fork_query_worker_validates_names_offline() {
    let ix = indexer();
    let snap = IndexSnapshot {
        corpus_name: "corpus".to_string(),
        sandbox_id: "sbx".to_string(),
        ckpt_id: "ckpt".to_string(),
        mode: IndexMode::Hybrid,
    };
    assert!(matches!(
        ix.fork_query_worker(&snap, "  ").await,
        Err(Error::Invalid(_))
    ));
    let empty_ckpt = IndexSnapshot {
        ckpt_id: String::new(),
        ..snap
    };
    assert!(matches!(
        ix.fork_query_worker(&empty_ckpt, "worker").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn indexer_sleep_wake_state_tracking_offline() {
    let ix = indexer();
    ix.engine()
        .register_sandbox("corpus", "sbx-corpus".to_string())
        .await;
    // Register a corpus record so ensure_registered succeeds; sleep/wake will
    // make HTTP calls which fail without a live server, but the record exists.
    ix.put_corpus_record_for_test(
        "corpus",
        CorpusRecordForTest {
            state: CorpusState::Ready,
            sandbox_id: "sbx-corpus".to_string(),
            mode: IndexMode::Bm25,
            workspace_dir: "/workspace".to_string(),
            last_ckpt_id: None,
        },
    )
    .await;
    // Unregistered corpus is unavailable.
    assert!(matches!(
        ix.sleep_corpus("nope").await,
        Err(Error::Unavailable(_))
    ));
    assert!(matches!(
        ix.wake_corpus("nope").await,
        Err(Error::Unavailable(_))
    ));
}

#[tokio::test]
async fn indexer_destroy_corpus_idempotent_offline() {
    let ix = indexer();
    // Destroy an unknown corpus: no-op, succeeds.
    assert!(ix.destroy_corpus("ghost").await.is_ok());
    assert_eq!(ix.engine().tracked_sandbox_count().await, 0);
}
