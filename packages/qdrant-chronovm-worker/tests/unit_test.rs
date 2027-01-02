//! Comprehensive unit tests for the Qdrant ChronoVM worker crate.

use qdrant_chronovm_worker::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_qdrant_command, build_read_file_script, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, ChronoVmEngine, ChronoVmQdrantWorker, CreateSandboxRequest, Error, ErrorKind,
    ExecOutcome, ExecResponse, QdrantBenchOutcome, QdrantBenchSpec, QdrantDistance, QdrantEnvReason,
    QdrantFanoutReport, QdrantKvmWorker, QdrantWorkspace, QdrantWorkspaceSnapshot,
    QdrantWorkspaceSpec, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_QDRANT_WORKDIR, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__QDRANT_CVM_EXIT__:");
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

// ---------------------------------------------------------------------------
// shell quoting
// ---------------------------------------------------------------------------

#[test]
fn t07_shell_quote_plain() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn t08_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn t09_shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn t10_shell_quote_spaces_and_dollars() {
    assert_eq!(shell_quote("a b $HOME"), "'a b $HOME'");
}

#[test]
fn t11_shell_quote_newline_preserved_inside_quotes() {
    let q = shell_quote("line1\nline2");
    assert!(q.starts_with('\''));
    assert!(q.ends_with('\''));
    assert!(q.contains('\n'));
}

// ---------------------------------------------------------------------------
// export env wrapping
// ---------------------------------------------------------------------------

#[test]
fn t12_build_env_export_simple() {
    assert_eq!(build_env_export("FOO", "bar"), "export 'FOO'='bar'");
}

#[test]
fn t13_build_env_export_quoting() {
    assert_eq!(
        build_env_export("MSG", "it's $1"),
        r"export 'MSG'='it'\''s $1'"
    );
}

#[test]
fn t14_build_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command("qdrant-bench run .", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && qdrant-bench run .");
}

#[test]
fn t15_build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("qdrant-bench run .", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && qdrant-bench run .");
}

#[test]
fn t16_build_env_and_cwd_command_both() {
    let cmd = build_env_and_cwd_command(
        "qdrant-bench run .",
        Some("/src"),
        &[("CI", "true"), ("EF", "128")],
    );
    assert_eq!(
        cmd,
        "cd '/src' && export 'CI'='true' && export 'EF'='128' && qdrant-bench run ."
    );
}

#[test]
fn t17_build_env_and_cwd_command_no_cwd() {
    let cmd = build_env_and_cwd_command("echo hi", None, &[]);
    assert_eq!(cmd, "echo hi");
}

#[test]
fn t18_build_env_and_cwd_command_blank_cwd_ignored() {
    let cmd = build_env_and_cwd_command("echo hi", Some("   "), &[]);
    assert_eq!(cmd, "echo hi");
}

// ---------------------------------------------------------------------------
// build_qdrant_command
// ---------------------------------------------------------------------------

#[test]
fn t19_build_qdrant_command_minimal() {
    let spec = QdrantBenchSpec::new("job-0", "qdrant-bench", "docs");
    let rendered = spec.rendered_command();
    match rendered {
        Ok(c) => {
            assert!(c.starts_with("'qdrant-bench'"), "cmd was: {c}");
            assert!(c.contains("--collection 'docs'"));
            assert!(c.contains("--distance Cosine"));
            assert!(c.contains("--dim 384"));
            assert!(c.contains("--top-k 10"));
            assert!(!c.contains("--ef"));
            assert!(!c.contains("--filter"));
        }
        Err(e) => panic!("unexpected error: {e}"),
    }
}

#[test]
fn t20_build_qdrant_command_all_distances() {
    for (dist, expect) in [
        (QdrantDistance::Cosine, "Cosine"),
        (QdrantDistance::Euclid, "Euclid"),
        (QdrantDistance::Dot, "Dot"),
        (QdrantDistance::Manhattan, "Manhattan"),
    ] {
        let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_distance(dist);
        let cmd = match spec.rendered_command() {
            Ok(c) => c,
            Err(e) => panic!("render failed for {expect}: {e}"),
        };
        assert!(cmd.contains(&format!("--distance {expect}")), "cmd was: {cmd}");
    }
}

#[test]
fn t21_build_qdrant_command_blank_runner_errors() {
    let spec = QdrantBenchSpec::new("job-0", "   ", "docs");
    let err = build_qdrant_command(&spec).err();
    match err {
        Some(Error::Invalid(msg)) => assert!(msg.contains("runner command"), "msg was: {msg}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t22_build_qdrant_command_runner_path_quoted() {
    let spec = QdrantBenchSpec::new("job-0", "/usr/local/bin/qdrant-bench", "docs");
    let rendered = spec.rendered_command();
    match rendered {
        Ok(c) => assert!(c.starts_with("'/usr/local/bin/qdrant-bench'")),
        Err(e) => panic!("unexpected error: {e}"),
    }
}

#[test]
fn t23_build_qdrant_command_ef_and_filter() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c")
        .with_ef_search(128)
        .with_filter_json(r#"{"must":[{"key":"lang","match":{"value":"en"}}]}"#);
    let rendered = spec.rendered_command();
    match rendered {
        Ok(c) => {
            assert!(c.contains("--ef 128"), "cmd was: {c}");
            assert!(
                c.contains(r#"--filter '{"must":[{"key":"lang","match":{"value":"en"}}]}'"#),
                "cmd was: {c}"
            );
        }
        Err(e) => panic!("unexpected error: {e}"),
    }
}

#[test]
fn t24_build_qdrant_command_zero_ef_omitted() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_ef_search(0);
    let rendered = spec.rendered_command();
    match rendered {
        Ok(c) => assert!(!c.contains("--ef"), "cmd was: {c}"),
        Err(e) => panic!("unexpected error: {e}"),
    }
}

#[test]
fn t25_build_qdrant_command_blank_filter_omitted() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_filter_json("   ");
    let rendered = spec.rendered_command();
    match rendered {
        Ok(c) => assert!(!c.contains("--filter"), "cmd was: {c}"),
        Err(e) => panic!("unexpected error: {e}"),
    }
}

#[test]
fn t26_build_qdrant_command_collection_quoted() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "my docs (v2)");
    let rendered = spec.rendered_command();
    match rendered {
        Ok(c) => assert!(c.contains("--collection 'my docs (v2)'"), "cmd was: {c}"),
        Err(e) => panic!("unexpected error: {e}"),
    }
}

#[test]
fn t27_bench_spec_custom_dim_and_topk() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c")
        .with_vector_dim(768)
        .with_top_k(50);
    let rendered = spec.rendered_command();
    match rendered {
        Ok(c) => {
            assert!(c.contains("--dim 768"));
            assert!(c.contains("--top-k 50"));
        }
        Err(e) => panic!("unexpected error: {e}"),
    }
}

#[test]
fn t28_bench_spec_rendered_command_matches_builder() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_ef_search(16);
    let direct = build_qdrant_command(&spec);
    let via_spec = spec.rendered_command();
    match (direct, via_spec) {
        (Ok(a), Ok(b)) => assert_eq!(a, b),
        _ => panic!("both renderings must succeed"),
    }
}

// ---------------------------------------------------------------------------
// workspace spec
// ---------------------------------------------------------------------------

#[test]
fn t29_workspace_spec_valid() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace");
    assert!(spec.validate().is_ok());
    assert_eq!(spec.workspace_id, "env-1");
    assert_eq!(spec.storage_dir, "/data/qdrant");
    assert_eq!(spec.workdir, "/workspace");
}

#[test]
fn t30_workspace_spec_empty_workspace_id() {
    let spec = QdrantWorkspaceSpec::new("  ", "/data/qdrant", "/workspace");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("workspace_id")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t31_workspace_spec_relative_storage_dir() {
    let spec = QdrantWorkspaceSpec::new("env-1", "relative/dir", "/workspace");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("storage_dir")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t32_workspace_spec_relative_workdir() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "workspace");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("workdir")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t33_workspace_spec_empty_template() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace").with_template("  ");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("template")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t34_workspace_spec_zero_vcpus() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace").with_sizing(0, 2048);
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("vcpus")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t35_workspace_spec_zero_mem() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace").with_sizing(2, 0);
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("mem_mib")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t36_workspace_spec_empty_env_key() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace").with_env("  ", "v");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("env")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t37_workspace_spec_defaults_from_template() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
}

#[test]
fn t38_workspace_spec_builder_chaining() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace")
        .with_template("coding-agent")
        .with_sizing(8, 16384)
        .with_env("CI", "true")
        .with_env("QDRANT_URL", "http://localhost:6333");
    assert_eq!(spec.template, "coding-agent");
    assert_eq!(spec.vcpus, 8);
    assert_eq!(spec.mem_mib, 16384);
    assert_eq!(spec.env_vars.len(), 2);
    assert!(spec.validate().is_ok());
}

#[test]
fn t39_collection_config_path() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace");
    assert_eq!(spec.collection_config_path(), "/workspace/qdrant-collection.json");
}

#[test]
fn t40_collection_config_path_trailing_slash() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace/");
    assert_eq!(spec.collection_config_path(), "/workspace/qdrant-collection.json");
}

// ---------------------------------------------------------------------------
// bench spec validation
// ---------------------------------------------------------------------------

#[test]
fn t41_bench_spec_valid() {
    let spec = QdrantBenchSpec::new("job-0", "qdrant-bench", "docs");
    assert!(spec.validate().is_ok());
    assert_eq!(spec.job_id, "job-0");
    assert_eq!(spec.runner_cmd, "qdrant-bench");
    assert_eq!(spec.collection, "docs");
}

#[test]
fn t42_bench_spec_empty_job_id() {
    let spec = QdrantBenchSpec::new("", "qdrant-bench", "docs");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("job_id")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t43_bench_spec_empty_runner_cmd() {
    let spec = QdrantBenchSpec::new("j", "", "docs");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("runner_cmd")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t44_bench_spec_empty_collection() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "  ");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("collection")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t45_bench_spec_zero_vector_dim() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_vector_dim(0);
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("vector_dim")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t46_bench_spec_zero_top_k() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_top_k(0);
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("top_k")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t47_bench_spec_zero_ef_search() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_ef_search(0);
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("ef_search")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t48_bench_spec_blank_filter_json() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_filter_json("   ");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("filter_json")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t49_bench_spec_empty_env_key() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_env("", "v");
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("env")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t50_bench_spec_zero_timeout() {
    let spec = QdrantBenchSpec::new("j", "qdrant-bench", "c").with_timeout(0);
    match spec.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("timeout")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t51_bench_spec_flags_chainable() {
    let spec = QdrantBenchSpec::new("job-9", "qdrant-bench", "docs")
        .with_distance(QdrantDistance::Dot)
        .with_vector_dim(1536)
        .with_top_k(100)
        .with_ef_search(256)
        .with_filter_json("{}")
        .with_cwd("/workspace/evals")
        .with_env("RAG_MODE", "hybrid")
        .with_timeout(600);
    assert_eq!(spec.distance, QdrantDistance::Dot);
    assert_eq!(spec.vector_dim, 1536);
    assert_eq!(spec.top_k, 100);
    assert_eq!(spec.ef_search, Some(256));
    assert_eq!(spec.filter_json.as_deref(), Some("{}"));
    assert_eq!(spec.cwd.as_deref(), Some("/workspace/evals"));
    assert_eq!(spec.env.len(), 1);
    assert_eq!(spec.timeout_secs, Some(600));
    assert!(spec.validate().is_ok());
}

// ---------------------------------------------------------------------------
// distance enum
// ---------------------------------------------------------------------------

#[test]
fn t52_distance_as_str() {
    assert_eq!(QdrantDistance::Cosine.as_str(), "Cosine");
    assert_eq!(QdrantDistance::Euclid.as_str(), "Euclid");
    assert_eq!(QdrantDistance::Dot.as_str(), "Dot");
    assert_eq!(QdrantDistance::Manhattan.as_str(), "Manhattan");
}

#[test]
fn t53_distance_serde_snake_case() {
    let json = serde_json::to_string(&QdrantDistance::Manhattan).ok();
    match json {
        Some(s) => assert_eq!(s, "\"manhattan\""),
        None => panic!("serialize failed"),
    }
    let back: Result<QdrantDistance, _> = serde_json::from_str("\"euclid\"");
    match back {
        Ok(QdrantDistance::Euclid) => {}
        other => panic!("unexpected roundtrip: {other:?}"),
    }
}

#[test]
fn t54_distance_copy_eq() {
    let a = QdrantDistance::Cosine;
    let b = a;
    assert_eq!(a, b);
    assert_ne!(QdrantDistance::Cosine, QdrantDistance::Dot);
}

// ---------------------------------------------------------------------------
// env reason enum
// ---------------------------------------------------------------------------

#[test]
fn t55_env_reason_as_str() {
    assert_eq!(QdrantEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(QdrantEnvReason::NativeToolchainRequired.as_str(), "native_toolchain_required");
    assert_eq!(QdrantEnvReason::UntrustedCorpora.as_str(), "untrusted_corpora");
    assert_eq!(QdrantEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(QdrantEnvReason::ExplicitPolicyOverride.as_str(), "explicit_policy_override");
}

#[test]
fn t56_env_reason_serde_snake_case() {
    let json = serde_json::to_string(&QdrantEnvReason::IdleCostFreeze).ok();
    match json {
        Some(s) => assert_eq!(s, "\"idle_cost_freeze\""),
        None => panic!("serialize failed"),
    }
}

// ---------------------------------------------------------------------------
// command/timeout helpers
// ---------------------------------------------------------------------------

#[test]
fn t57_build_command_with_timeout() {
    let cmd = build_command_with_timeout("echo hi", Some("/tmp"), Some(30));
    assert_eq!(cmd, "timeout 30 sh -c 'cd '\\''/tmp'\\'' && echo hi'");
}

#[test]
fn t58_build_command_no_timeout() {
    assert_eq!(build_command_with_timeout("echo hi", None, None), "echo hi");
}

#[test]
fn t59_build_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("echo hi", None, Some(0));
    assert_eq!(cmd, "echo hi");
}

#[test]
fn t60_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

#[test]
fn t61_build_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX), "wrapped was: {wrapped}");
    assert!(wrapped.contains("__rc=$?"), "wrapped was: {wrapped}");
    assert!(wrapped.contains("echo hi"));
}

// ---------------------------------------------------------------------------
// sentinel extraction
// ---------------------------------------------------------------------------

#[test]
fn t62_extract_exit_code_qdrant_sentinel() {
    let (clean, code) = extract_exit_code("hello\n__QDRANT_CVM_EXIT__:0\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "hello\n");
}

#[test]
fn t63_extract_exit_code_nonzero() {
    let (clean, code) = extract_exit_code("out\n__QDRANT_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean, "out\n");
}

#[test]
fn t64_extract_exit_code_cmd_done_fallback() {
    let (_, code) = extract_exit_code("__CMD_DONE__:7\n");
    assert_eq!(code, 7);
}

#[test]
fn t65_extract_exit_code_qdrant_wins_over_cmd_done() {
    let (_, code) = extract_exit_code("__CMD_DONE__:1\n__QDRANT_CVM_EXIT__:5\n");
    assert_eq!(code, 5);
}

#[test]
fn t66_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("just output\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "just output\n");
}

#[test]
fn t67_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, 0);
    assert!(clean.is_empty());
}

#[test]
fn t68_extract_exit_code_malformed_sentinel_ignored() {
    let (_, code) = extract_exit_code("__QDRANT_CVM_EXIT__:not-a-number\n");
    assert_eq!(code, 0);
}

// ---------------------------------------------------------------------------
// base64 helpers
// ---------------------------------------------------------------------------

#[test]
fn t69_base64_roundtrip() {
    let bytes = b"qdrant collection payload".to_vec();
    let encoded = encode_base64(&bytes);
    let decoded = decode_base64_lenient(&encoded);
    match decoded {
        Some(v) => assert_eq!(v, bytes),
        None => panic!("decode failed"),
    }
}

#[test]
fn t70_decode_base64_lenient_strips_whitespace() {
    let encoded = encode_base64(b"hello");
    let with_ws = format!(" {} \n {} ", &encoded[..4], &encoded[4..]);
    let decoded = decode_base64_lenient(&with_ws);
    match decoded {
        Some(v) => assert_eq!(v, b"hello"),
        None => panic!("decode failed"),
    }
}

#[test]
fn t71_decode_base64_empty_is_empty_vec() {
    let decoded = decode_base64_lenient("   \n ");
    match decoded {
        Some(v) => assert!(v.is_empty()),
        None => panic!("empty input should decode to empty vec"),
    }
}

#[test]
fn t72_decode_base64_invalid_returns_none() {
    assert!(decode_base64_lenient("not valid base64!!").is_none());
}

// ---------------------------------------------------------------------------
// file scripts
// ---------------------------------------------------------------------------

#[test]
fn t73_write_and_read_file_scripts() {
    let w = build_write_file_script("/workspace/out.txt", "aGVsbG8=");
    assert!(w.contains("base64 -d"), "script was: {w}");
    assert!(w.contains("/workspace/out.txt"), "script was: {w}");
    assert!(w.contains("mkdir -p"), "script was: {w}");

    let r = build_read_file_script("/workspace/out.txt");
    assert!(r.starts_with("base64 "), "script was: {r}");
    assert!(r.contains("/workspace/out.txt"), "script was: {r}");
}

#[test]
fn t74_mkdir_script_quoted() {
    let script = build_mkdir_script("/my dir/data");
    assert_eq!(script, "mkdir -p '/my dir/data'");
}

// ---------------------------------------------------------------------------
// error mapping
// ---------------------------------------------------------------------------

#[test]
fn t75_map_status_error_auth() {
    let status = match reqwest::StatusCode::from_u16(401) {
        Ok(s) => s,
        Err(_) => panic!("status build failed"),
    };
    let err = map_status_error(status, "no", "exec");
    match err {
        Error::Denied(msg) => assert!(msg.contains("401")),
        other => panic!("expected Denied, got {other:?}"),
    }
}

#[test]
fn t76_map_status_error_not_found() {
    let status = reqwest::StatusCode::from_u16(404).ok();
    let status = match status {
        Some(s) => s,
        None => panic!("status build failed"),
    };
    let err = map_status_error(status, "gone", "destroy");
    match err {
        Error::Unavailable(msg) => assert!(msg.contains("404")),
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

#[test]
fn t77_map_status_error_conflict() {
    let status = reqwest::StatusCode::from_u16(409).ok();
    let status = match status {
        Some(s) => s,
        None => panic!("status build failed"),
    };
    let err = map_status_error(status, "conflict", "fork");
    match err {
        Error::Invalid(msg) => assert!(msg.contains("409")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t78_map_status_error_rate_limit() {
    let status = reqwest::StatusCode::from_u16(429).ok();
    let status = match status {
        Some(s) => s,
        None => panic!("status build failed"),
    };
    let err = map_status_error(status, "slow down", "exec");
    match err {
        Error::Unavailable(msg) => assert!(msg.contains("429")),
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

#[test]
fn t79_map_status_error_other_is_http() {
    let status = reqwest::StatusCode::from_u16(500).ok();
    let status = match status {
        Some(s) => s,
        None => panic!("status build failed"),
    };
    let err = map_status_error(status, "boom", "checkpoint");
    match err {
        Error::Http { operation, message } => {
            assert_eq!(operation, "checkpoint");
            assert!(message.contains("500"));
        }
        other => panic!("expected Http, got {other:?}"),
    }
}

#[test]
fn t80_error_kind_display() {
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
fn t81_error_variants_classify() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(Error::State("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(
        Error::Http { operation: "a", message: "b".into() }.kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Decode { operation: "a", message: "b".into() }.kind(),
        ErrorKind::Failed
    );
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(Error::CleanupUnconfirmed("x".into()).kind(), ErrorKind::CleanupUnconfirmed);
}

#[test]
fn t82_missing_api_key_message_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"), "msg was: {msg}");
}

#[test]
fn t83_from_serde_json_error() {
    let err: Error = match serde_json::from_str::<serde_json::Value>("{bad json") {
        Err(e) => Error::from(e),
        Ok(_) => panic!("expected parse failure"),
    };
    match err {
        Error::Decode { operation, .. } => assert_eq!(operation, "json"),
        other => panic!("expected Decode, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// config
// ---------------------------------------------------------------------------

#[test]
fn t84_config_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://example.com/", "k");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
}

#[test]
fn t85_config_builder_overrides() {
    let cfg = ChronoVmConfig::new("https://example.com", "k")
        .with_template("custom-template")
        .with_vcpus(8)
        .with_mem_mib(4096)
        .with_workdir("/work");
    assert_eq!(cfg.template, "custom-template");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/work");
}

#[test]
fn t86_config_from_env_missing_key() {
    // CHRONOVM_API_KEY is not set in the test environment by default; if it
    // happens to be set, from_env must at least succeed.
    let result = ChronoVmConfig::from_env();
    match result {
        Err(Error::MissingApiKey) => {}
        Ok(cfg) => assert!(!cfg.api_key.is_empty()),
        Err(other) => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn t87_config_from_lookup_filters_blank() {
    let lookup = ChronoVmConfig::from_lookup("CHRONOVM_TEST_DEFINITELY_UNSET_VAR_XYZ");
    assert!(lookup.is_none());
}

// ---------------------------------------------------------------------------
// client & engine offline construction
// ---------------------------------------------------------------------------

#[test]
fn t88_client_builds_offline() {
    let client = ChronoVmClient::from_api_key("k");
    match client {
        Ok(c) => assert_eq!(c.base_url(), DEFAULT_BASE_URL),
        Err(e) => panic!("client build failed: {e}"),
    }
}

#[test]
fn t89_client_url_helpers() {
    let client = ChronoVmClient::from_api_key("k");
    let client = match client {
        Ok(c) => c,
        Err(e) => panic!("client build failed: {e}"),
    };
    assert_eq!(client.collection_url("/edge/v1/x"), "https://chronovm.com/edge/v1/x");
    assert_eq!(
        client.collection_url("edge/v1/x"),
        "https://chronovm.com/edge/v1/x"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "/exec"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/exec"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "exec"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/exec"
    );
}

#[test]
fn t90_engine_builds_offline_with_defaults() {
    let engine = ChronoVmEngine::from_api_key("k");
    match engine {
        Ok(e) => {
            assert_eq!(e.config().base_url, DEFAULT_BASE_URL);
            assert_eq!(e.config().template, DEFAULT_TEMPLATE);
        }
        Err(e) => panic!("engine build failed: {e}"),
    }
}

#[tokio::test]
async fn t91_engine_clone_for_parallel_has_fresh_registry() {
    let engine = ChronoVmEngine::from_api_key("k");
    let engine = match engine {
        Ok(e) => e,
        Err(e) => panic!("engine build failed: {e}"),
    };
    engine.register_sandbox("main", "sb-main".to_string()).await;
    assert_eq!(engine.tracked_sandbox_count().await, 1);

    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);

    clone.register_sandbox("branch-0", "sb-branch".to_string()).await;
    assert_eq!(clone.tracked_sandbox_count().await, 1);
    // Parent registry untouched by the clone.
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(engine.resolve_sandbox_id("main").await, "sb-main");
}

#[tokio::test]
async fn t92_engine_register_resolve_unregister() {
    let engine = ChronoVmEngine::from_api_key("k");
    let engine = match engine {
        Ok(e) => e,
        Err(e) => panic!("engine build failed: {e}"),
    };
    // Unknown name resolves to itself.
    assert_eq!(engine.resolve_sandbox_id("mystery").await, "mystery");

    engine.register_sandbox("ws", "sb-9".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("ws").await, "sb-9");
    assert_eq!(engine.tracked_sandbox_names().await, vec!["ws".to_string()]);

    let taken = engine.unregister_take_sandbox("ws").await;
    match taken {
        Some(id) => assert_eq!(id, "sb-9"),
        None => panic!("unregister should return the id"),
    }
    assert_eq!(engine.tracked_sandbox_count().await, 0);

    // Unregistering twice is harmless.
    let again = engine.unregister_take_sandbox("ws").await;
    assert!(again.is_none());
}

// ---------------------------------------------------------------------------
// exec response normalization
// ---------------------------------------------------------------------------

#[test]
fn t93_exec_response_outcome_no_sentinel() {
    let resp: ExecResponse = match serde_json::from_str(
        r#"{"stdout":"hello","stderr":"","exit_code":0}"#,
    ) {
        Ok(v) => v,
        Err(e) => panic!("json parse failed: {e}"),
    };
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.stdout, "hello\n");
    assert!(outcome.is_success());
}

#[test]
fn t94_exec_response_outcome_with_sentinel() {
    let resp: ExecResponse = match serde_json::from_str(r#"{"stdout":"result\n__QDRANT_CVM_EXIT__:3","stderr":"warn","exit_code":0}"#) {
        Ok(v) => v,
        Err(e) => panic!("json parse failed: {e}"),
    };
    let outcome = resp.into_outcome();
    assert_eq!(outcome.exit_code, 3);
    assert_eq!(outcome.stdout, "result\n");
    assert_eq!(outcome.stderr, "warn");
    assert!(!outcome.is_success());
}

#[test]
fn t95_exec_response_daemon_priority() {
    let resp: ExecResponse = match serde_json::from_str(r#"{"stdout":"top","daemon":{"clean_stdout":"clean","exit_code":9}}"#) {
        Ok(v) => v,
        Err(e) => panic!("json parse failed: {e}"),
    };
    let outcome = resp.into_outcome();
    assert_eq!(outcome.stdout, "clean\n");
    assert_eq!(outcome.exit_code, 9);
}

#[test]
fn t96_create_request_serialization() {
    let req = CreateSandboxRequest {
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: 4,
        mem_mib: 8192,
    };
    let json = serde_json::to_value(&req).ok();
    let json = match json {
        Some(v) => v,
        None => panic!("serialize failed"),
    };
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 4);
    assert_eq!(json["mem_mib"], 8192);
}

// ---------------------------------------------------------------------------
// checkpoint extraction
// ---------------------------------------------------------------------------

#[test]
fn t97_extract_checkpoint_id_daemon() {
    let v: serde_json::Value = match serde_json::from_str(r#"{"daemon":{"ckpt_id":"ck-1"}}"#) {
        Ok(v) => v,
        Err(e) => panic!("json parse failed: {e}"),
    };
    match extract_checkpoint_id(&v) {
        Some(id) => assert_eq!(id, "ck-1"),
        None => panic!("extract failed"),
    }
}

#[test]
fn t98_extract_checkpoint_id_top_level() {
    let v: serde_json::Value = match serde_json::from_str(r#"{"checkpoint_id":"ck-2"}"#) {
        Ok(v) => v,
        Err(e) => panic!("json parse failed: {e}"),
    };
    match extract_checkpoint_id(&v) {
        Some(id) => assert_eq!(id, "ck-2"),
        None => panic!("extract failed"),
    }
}

#[test]
fn t99_extract_checkpoint_id_missing() {
    let v = serde_json::json!({"nothing": true});
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t100_extract_checkpoint_id_prefers_daemon() {
    let v: serde_json::Value = match serde_json::from_str(r#"{"daemon":{"ckpt_id":"ck-daemon"},"id":"ck-top"}"#) {
        Ok(v) => v,
        Err(e) => panic!("json parse failed: {e}"),
    };
    match extract_checkpoint_id(&v) {
        Some(id) => assert_eq!(id, "ck-daemon"),
        None => panic!("extract failed"),
    }
}

// ---------------------------------------------------------------------------
// serde roundtrips
// ---------------------------------------------------------------------------

#[test]
fn t101_workspace_spec_serde_roundtrip() {
    let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace")
        .with_env("CI", "true");
    let json = serde_json::to_string(&spec).ok();
    let json = match json {
        Some(j) => j,
        None => panic!("serialize failed"),
    };
    let back: Result<QdrantWorkspaceSpec, _> = serde_json::from_str(&json);
    match back {
        Ok(s) => assert_eq!(s, spec),
        Err(e) => panic!("roundtrip failed: {e}"),
    }
}

#[test]
fn t102_bench_spec_serde_roundtrip() {
    let spec = QdrantBenchSpec::new("job-0", "qdrant-bench", "docs")
        .with_ef_search(64)
        .with_filter_json("{}")
        .with_timeout(60);
    let json = serde_json::to_string(&spec).ok();
    let json = match json {
        Some(j) => j,
        None => panic!("serialize failed"),
    };
    let back: Result<QdrantBenchSpec, _> = serde_json::from_str(&json);
    match back {
        Ok(s) => assert_eq!(s, spec),
        Err(e) => panic!("roundtrip failed: {e}"),
    }
}

#[test]
fn t103_bench_outcome_serde_roundtrip() {
    let outcome = QdrantBenchOutcome {
        job_id: "job-0".to_string(),
        collection: "docs".to_string(),
        workspace_id: "env-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 123,
    };
    let json = serde_json::to_string(&outcome).ok();
    let json = match json {
        Some(j) => j,
        None => panic!("serialize failed"),
    };
    let back: Result<QdrantBenchOutcome, _> = serde_json::from_str(&json);
    match back {
        Ok(o) => assert_eq!(o, outcome),
        Err(e) => panic!("roundtrip failed: {e}"),
    }
}

#[test]
fn t104_snapshot_serde_roundtrip() {
    let snap = QdrantWorkspaceSnapshot::new("env-1", "ck-1", "qdrant:env-1:k");
    let json = serde_json::to_string(&snap).ok();
    let json = match json {
        Some(j) => j,
        None => panic!("serialize failed"),
    };
    let back: Result<QdrantWorkspaceSnapshot, _> = serde_json::from_str(&json);
    match back {
        Ok(s) => assert_eq!(s, snap),
        Err(e) => panic!("roundtrip failed: {e}"),
    }
}

#[test]
fn t105_workspace_handle_serde_roundtrip() {
    let ws = QdrantWorkspace {
        workspace_id: "env-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        storage_dir: "/data/qdrant".to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("CI".to_string(), "true".to_string())],
        collection_config_path: "/workspace/qdrant-collection.json".to_string(),
        frozen: false,
    };
    let json = serde_json::to_string(&ws).ok();
    let json = match json {
        Some(j) => j,
        None => panic!("serialize failed"),
    };
    let back: Result<QdrantWorkspace, _> = serde_json::from_str(&json);
    match back {
        Ok(w) => assert_eq!(w, ws),
        Err(e) => panic!("roundtrip failed: {e}"),
    }
}

// ---------------------------------------------------------------------------
// report/outcome helpers
// ---------------------------------------------------------------------------

#[test]
fn t106_report_retally_all_pass() {
    let mut report = QdrantFanoutReport {
        checkpoint_id: "ck-1".to_string(),
        outcomes: vec![mk_outcome("j0", 0), mk_outcome("j1", 0)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert!(report.all_passed());
}

#[test]
fn t107_report_retally_mixed() {
    let mut report = QdrantFanoutReport {
        checkpoint_id: "ck-1".to_string(),
        outcomes: vec![mk_outcome("j0", 0), mk_outcome("j1", 1), mk_outcome("j2", 2)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 2);
    assert!(!report.all_passed());
}

#[test]
fn t108_report_empty_not_all_passed() {
    let report = QdrantFanoutReport {
        checkpoint_id: "ck-1".to_string(),
        outcomes: Vec::new(),
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t109_outcome_is_success() {
    assert!(mk_outcome("j", 0).is_success());
    assert!(!mk_outcome("j", 1).is_success());
    assert!(!mk_outcome("j", 124).is_success());
}

#[test]
fn t110_snapshot_validation() {
    let ok = QdrantWorkspaceSnapshot::new("env", "ck", "key");
    assert!(ok.validate().is_ok());
    let bad = QdrantWorkspaceSnapshot::new(" ", "ck", "key");
    match bad.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("workspace_id")),
        other => panic!("expected Invalid, got {other:?}"),
    }
    let bad = QdrantWorkspaceSnapshot::new("env", "  ", "key");
    match bad.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("checkpoint_id")),
        other => panic!("expected Invalid, got {other:?}"),
    }
    let bad = QdrantWorkspaceSnapshot::new("env", "ck", "");
    match bad.validate() {
        Err(Error::Invalid(msg)) => assert!(msg.contains("cache_key")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t111_workspace_helpers() {
    let ws = QdrantWorkspace {
        workspace_id: "env-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        storage_dir: "/data/qdrant".to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("CI".to_string(), "true".to_string())],
        collection_config_path: "/workspace/qdrant-collection.json".to_string(),
        frozen: false,
    };
    assert!(ws.is_ready());
    let pairs = ws.env_pairs();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0], ("CI", "true"));

    let mut frozen_ws = ws.clone();
    frozen_ws.frozen = true;
    assert!(!frozen_ws.is_ready());
}

#[test]
fn t112_derive_cache_key_deterministic_and_sensitive() {
    let k1 = derive_cache_key(&[("a.json", b"1")]);
    let k2 = derive_cache_key(&[("a.json", b"1")]);
    let k3 = derive_cache_key(&[("a.json", b"2")]);
    let k4 = derive_cache_key(&[("b.json", b"1")]);
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
    assert_ne!(k1, k4);
    assert!(k1.starts_with("fnv1a:"));
}

#[test]
fn t113_derive_cache_key_order_sensitive() {
    let k1 = derive_cache_key(&[("a", b"1"), ("b", b"2")]);
    let k2 = derive_cache_key(&[("b", b"2"), ("a", b"1")]);
    assert_ne!(k1, k2);
}

#[test]
fn t114_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}

// ---------------------------------------------------------------------------
// worker offline behavior (no network)
// ---------------------------------------------------------------------------


fn mk_worker() -> ChronoVmQdrantWorker {
    let engine = ChronoVmEngine::from_api_key("k");
    let engine = match engine {
        Ok(e) => e,
        Err(e) => panic!("engine build failed: {e}"),
    };
    ChronoVmQdrantWorker::new(engine)
}

fn mk_outcome(job_id: &str, exit_code: i32) -> QdrantBenchOutcome {
    QdrantBenchOutcome {
        job_id: job_id.to_string(),
        collection: "docs".to_string(),
        workspace_id: "env-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        exit_code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 0,
    }
}

#[tokio::test]
async fn t115_worker_builds_offline() {
    let worker = mk_worker();
    assert_eq!(worker.worker_name(), "chronovm-qdrant-worker");
    assert_eq!(worker.tracked_workspace_count().await, 0);
    assert_eq!(worker.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t116_worker_arc_construction() {
    let worker = ChronoVmQdrantWorker::arc(
        match ChronoVmEngine::from_api_key("k") {
            Ok(e) => e,
            Err(_) => panic!("engine build failed"),
        },
    );
    assert_eq!(worker.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t117_worker_unknown_workspace_state_error() {
    let worker = mk_worker();
    let err = worker.run_bench("nope", &QdrantBenchSpec::new("j", "qdrant-bench", "c")).await.err();
    match err {
        Some(Error::State(msg)) => assert!(msg.contains("nope"), "msg was: {msg}"),
        other => panic!("expected State, got {other:?}"),
    }
}

#[tokio::test]
async fn t118_worker_run_bench_empty_workspace_id() {
    let worker = mk_worker();
    let err = worker.run_bench("  ", &QdrantBenchSpec::new("j", "qdrant-bench", "c")).await.err();
    match err {
        Some(Error::Invalid(msg)) => assert!(msg.contains("workspace_id")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[tokio::test]
async fn t119_worker_read_file_empty_paths() {
    let worker = mk_worker();
    let err = worker.read_workspace_file("", "/x").await.err();
    match err {
        Some(Error::Invalid(_)) => {}
        other => panic!("expected Invalid, got {other:?}"),
    }
    let err = worker.read_workspace_file("env", "").await.err();
    match err {
        Some(Error::Invalid(_)) => {}
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[tokio::test]
async fn t120_worker_snapshot_empty_cache_key() {
    let worker = mk_worker();
    let err = worker.snapshot_collection_workspace("env", "  ").await.err();
    match err {
        Some(Error::Invalid(msg)) => assert!(msg.contains("cache_key")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[tokio::test]
async fn t121_worker_fanout_empty_benches() {
    let worker = mk_worker();
    let snap = QdrantWorkspaceSnapshot::new("env", "ck", "qdrant:env:k");
    let err = worker.fanout_benches_cow("env", &snap, &[]).await.err();
    match err {
        Some(Error::Invalid(msg)) => assert!(msg.contains("benches")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[tokio::test]
async fn t122_worker_fanout_too_wide() {
    let worker = mk_worker();
    let snap = QdrantWorkspaceSnapshot::new("env", "ck", "qdrant:env:k");
    let benches: Vec<QdrantBenchSpec> = (0..33)
        .map(|i| QdrantBenchSpec::new(format!("j{i}"), "qdrant-bench", "c"))
        .collect();
    let err = worker.fanout_benches_cow("env", &snap, &benches).await.err();
    match err {
        Some(Error::Invalid(msg)) => assert!(msg.contains("32"), "msg was: {msg}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[tokio::test]
async fn t123_worker_fanout_snapshot_env_mismatch() {
    let worker = mk_worker();
    // Unknown parent workspace: require_workspace rejects before the
    // snapshot/parent mismatch check fires, with a clear state error.
    let snap = QdrantWorkspaceSnapshot::new("env-b", "ck", "qdrant:env-b:k");
    let benches = [QdrantBenchSpec::new("j", "qdrant-bench", "c")];
    let err = worker.fanout_benches_cow("env-a", &snap, &benches).await.err();
    match err {
        Some(Error::State(msg)) => assert!(msg.contains("env-a"), "msg was: {msg}"),
        other => panic!("expected State, got {other:?}"),
    }
}

#[tokio::test]
async fn t124_worker_destroy_unknown_workspace_is_idempotent() {
    let worker = mk_worker();
    // No network call happens because nothing is registered; destroy of an
    // unregistered name is a clean no-op.
    let result = worker.destroy_workspace("never-existed").await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn t125_worker_destroy_all_offline_clean() {
    let worker = mk_worker();
    let result = worker.destroy_all().await;
    assert!(result.is_ok());
    assert_eq!(worker.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t126_worker_sync_collection_config_empty_inputs() {
    let worker = mk_worker();
    let err = worker.sync_collection_config("", "{}").await.err();
    match err {
        Some(Error::Invalid(msg)) => assert!(msg.contains("workspace_id")),
        other => panic!("expected Invalid, got {other:?}"),
    }
    let worker = mk_worker();
    let err = worker.sync_collection_config("env", "  ").await.err();
    match err {
        Some(Error::Invalid(msg)) => assert!(msg.contains("config")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[tokio::test]
async fn t127_worker_provision_empty_workspace_id_invalid() {
    let worker = mk_worker();
    let spec = QdrantWorkspaceSpec::new("", "/data", "/workspace");
    let err = worker.provision_workspace(&spec).await.err();
    match err {
        Some(Error::Invalid(msg)) => assert!(msg.contains("workspace_id")),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn t128_exec_outcome_struct() {
    let out = ExecOutcome {
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(out.is_success());
    let failed = ExecOutcome {
        stdout: String::new(),
        stderr: "boom".to_string(),
        exit_code: 1,
    };
    assert!(!failed.is_success());
}

#[test]
fn t129_default_qdrant_workdir() {
    assert_eq!(DEFAULT_QDRANT_WORKDIR, "/workspace");
}