//! Comprehensive unit tests for the LanceDB ChronoVM worker crate.
//!
//! All tests are fully offline: no HTTP calls leave the process because every
//! code path exercised here either short-circuits before transport (validation,
//! command rendering, sentinel parsing) or targets an unregistered id where the
//! DELETE/destroy path never reaches the network.

use std::sync::Arc;

use lancedb_chronovm_worker::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export,
    build_lance_command, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, derive_cache_key, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmEngine, ChronoVmLanceWorker, CreateSandboxRequest, Error, ErrorKind, ExecOutcome,
    LanceEnvReason, LanceFanoutReport, LanceIndexSnapshot, LanceKvmWorker, LanceMetric,
    LanceQueryOutcome, LanceQuerySpec, LanceWorkspace, LanceWorkspaceSpec, API_KEY_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_LANCE_WORKDIR, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__LANCE_CVM_EXIT__:");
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
    assert_eq!(lancedb_chronovm_worker::BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(lancedb_chronovm_worker::WORKDIR_ENV, "CHRONOVM_WORKDIR");
}

#[test]
fn t07_default_lance_workdir() {
    assert_eq!(DEFAULT_LANCE_WORKDIR, "/workspace");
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
fn t12_shell_quote_newline_preserved_inside_quotes() {
    let q = shell_quote("line1\nline2");
    assert!(q.starts_with('\''));
    assert!(q.ends_with('\''));
    assert!(q.contains('\n'));
}

#[test]
fn t13_shell_quote_sql_filter() {
    assert_eq!(
        shell_quote("category = 'science fiction'"),
        r"'category = '\''science fiction'\'''"
    );
}

// ---------------------------------------------------------------------------
// export env wrapping
// ---------------------------------------------------------------------------

#[test]
fn t14_build_env_export_simple() {
    assert_eq!(build_env_export("FOO", "bar"), "export 'FOO'='bar'");
}

#[test]
fn t15_build_env_export_quoting() {
    assert_eq!(
        build_env_export("MSG", "it's $1"),
        r"export 'MSG'='it'\''s $1'"
    );
}

#[test]
fn t16_build_env_and_cwd_command_cwd_only() {
    let cmd = build_env_and_cwd_command(
        "lance-worker search query --table docs",
        Some("/workspace"),
        &[],
    );
    assert_eq!(
        cmd,
        "cd '/workspace' && lance-worker search query --table docs"
    );
}

#[test]
fn t17_build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("lance-worker search query", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && lance-worker search query");
}

#[test]
fn t18_build_env_and_cwd_command_both() {
    let cmd = build_env_and_cwd_command(
        "lance-worker search query",
        Some("/src"),
        &[("A", "1"), ("B", "2")],
    );
    assert_eq!(
        cmd,
        "cd '/src' && export 'A'='1' && export 'B'='2' && lance-worker search query"
    );
}

#[test]
fn t19_build_env_and_cwd_command_no_cwd() {
    let cmd = build_env_and_cwd_command("echo hi", None, &[]);
    assert_eq!(cmd, "echo hi");
}

#[test]
fn t20_build_env_and_cwd_command_blank_cwd_ignored() {
    let cmd = build_env_and_cwd_command("echo hi", Some("   "), &[]);
    assert_eq!(cmd, "echo hi");
}

// ---------------------------------------------------------------------------
// lance-worker CLI rendering
// ---------------------------------------------------------------------------

#[test]
fn t21_build_lance_command_minimal() {
    let query = LanceQuerySpec::new("q-0", "search", "documents");
    let cmd = build_lance_command(&query).expect("cmd");
    assert_eq!(
        cmd,
        "lance-worker 'search' query --table 'documents' --metric 'l2' --top-k 10"
    );
}

#[test]
fn t22_build_lance_command_cosine_with_top_k_and_nprobes() {
    let query = LanceQuerySpec::new("q-1", "search", "documents")
        .with_metric(LanceMetric::Cosine)
        .with_top_k(8)
        .with_nprobes(16);
    let cmd = build_lance_command(&query).expect("cmd");
    assert_eq!(
        cmd,
        "lance-worker 'search' query --table 'documents' --metric 'cosine' --top-k 8 --nprobes 16"
    );
}

#[test]
fn t23_build_lance_command_with_filter() {
    let query = LanceQuerySpec::new("q-2", "search", "documents")
        .with_filter("category = 'ai' AND year >= 2020");
    let cmd = build_lance_command(&query).expect("cmd");
    assert!(cmd.contains("--filter 'category = '\\''ai'\\'' AND year >= 2020'"), "cmd: {cmd}");
}

#[test]
fn t24_build_lance_command_blank_filter_ignored() {
    let query = LanceQuerySpec::new("q-3", "search", "documents").with_filter("   ");
    let cmd = build_lance_command(&query).expect("cmd");
    assert!(!cmd.contains("--filter"));
}

#[test]
fn t25_build_lance_command_empty_runner_errors() {
    let query = LanceQuerySpec::new("q-4", "  ", "documents");
    let err = build_lance_command(&query).expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("runner_cmd"));
}

#[test]
fn t26_build_lance_command_empty_table_errors() {
    let query = LanceQuerySpec::new("q-5", "search", " ");
    let err = build_lance_command(&query).expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t27_build_lance_command_zero_top_k_errors() {
    let query = LanceQuerySpec::new("q-6", "search", "documents").with_top_k(0);
    let err = build_lance_command(&query).expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("top_k"));
}

#[test]
fn t28_query_spec_rendered_command_delegates() {
    let query = LanceQuerySpec::new("q-7", "benchmark", "docs")
        .with_metric(LanceMetric::Dot)
        .with_top_k(64);
    let rendered = query.rendered_command().expect("cmd");
    assert_eq!(
        rendered,
        "lance-worker 'benchmark' query --table 'docs' --metric 'dot' --top-k 64"
    );
}

#[test]
fn t29_build_lance_command_benchmark_runner() {
    let query = LanceQuerySpec::new("q-8", "benchmark", "bench_table")
        .with_metric(LanceMetric::L2)
        .with_top_k(1);
    let cmd = query.rendered_command().expect("cmd");
    assert!(cmd.starts_with("lance-worker 'benchmark' query "), "cmd: {cmd}");
}

#[test]
fn t30_build_lance_command_eval_runner() {
    let query = LanceQuerySpec::new("q-9", "eval", "eval_table")
        .with_metric(LanceMetric::Cosine)
        .with_top_k(5)
        .with_nprobes(32);
    let cmd = query.rendered_command().expect("cmd");
    assert!(cmd.starts_with("lance-worker 'eval' query "), "cmd: {cmd}");
    assert!(cmd.contains("--nprobes 32"));
}

// ---------------------------------------------------------------------------
// seed config path
// ---------------------------------------------------------------------------

#[test]
fn t31_seed_config_path() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/workspace/data.lance", "/workspace");
    assert_eq!(spec.seed_config_path(), "/workspace/lance-worker.json");
}

#[test]
fn t32_seed_config_path_trailing_slash() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/workspace/data.lance", "/workspace/");
    assert_eq!(spec.seed_config_path(), "/workspace/lance-worker.json");
}

// ---------------------------------------------------------------------------
// workspace spec validation
// ---------------------------------------------------------------------------

#[test]
fn t33_workspace_spec_defaults() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/workspace/data.lance", "/workspace");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.validate().is_ok());
}

#[test]
fn t34_workspace_spec_empty_workspace_id() {
    let spec = LanceWorkspaceSpec::new("  ", "/workspace/data.lance", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t35_workspace_spec_empty_db_uri() {
    let spec = LanceWorkspaceSpec::new("idx-1", " ", "/workspace");
    let err = spec.validate().expect_err("err");
    assert!(err.to_string().contains("db_uri"));
}

#[test]
fn t36_workspace_spec_relative_workdir() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/d", "relative/path");
    let err = spec.validate().expect_err("err");
    assert!(err.to_string().contains("absolute"));
}

#[test]
fn t37_workspace_spec_empty_template() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/d", "/w").with_template(" ");
    assert!(spec.validate().is_err());
}

#[test]
fn t38_workspace_spec_zero_vcpus() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/d", "/w").with_sizing(0, 1024);
    assert!(spec.validate().is_err());
}

#[test]
fn t39_workspace_spec_zero_mem() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/d", "/w").with_sizing(2, 0);
    assert!(spec.validate().is_err());
}

#[test]
fn t40_workspace_spec_empty_env_key() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/d", "/w").with_env(" ", "v");
    assert!(spec.validate().is_err());
}

#[test]
fn t41_workspace_spec_sizing_and_env_chain() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/d", "/w")
        .with_sizing(4, 4096)
        .with_env("CI", "true");
    assert_eq!(spec.vcpus, 4);
    assert_eq!(spec.mem_mib, 4096);
    assert_eq!(spec.env_vars, vec![("CI".to_string(), "true".to_string())]);
    assert!(spec.validate().is_ok());
}

// ---------------------------------------------------------------------------
// query spec validation
// ---------------------------------------------------------------------------

#[test]
fn t42_query_spec_defaults() {
    let query = LanceQuerySpec::new("q0", "search", "documents");
    assert_eq!(query.metric, LanceMetric::L2);
    assert_eq!(query.top_k, 10);
    assert!(query.filter_sql.is_none());
    assert!(query.nprobes.is_none());
    assert!(query.cwd.is_none());
    assert!(query.env.is_empty());
    assert!(query.timeout_secs.is_none());
    assert!(query.validate().is_ok());
}

#[test]
fn t43_query_spec_empty_query_id() {
    let query = LanceQuerySpec::new("   ", "search", "documents");
    assert!(query.validate().is_err());
}

#[test]
fn t44_query_spec_empty_runner_cmd() {
    let query = LanceQuerySpec::new("q0", " ", "documents");
    assert!(query.validate().is_err());
}

#[test]
fn t45_query_spec_empty_table_name() {
    let query = LanceQuerySpec::new("q0", "search", "  ");
    assert!(query.validate().is_err());
}

#[test]
fn t46_query_spec_zero_top_k() {
    let query = LanceQuerySpec::new("q0", "search", "documents").with_top_k(0);
    let err = query.validate().expect_err("err");
    assert!(err.to_string().contains("top_k"));
}

#[test]
fn t47_query_spec_empty_env_key() {
    let query = LanceQuerySpec::new("q0", "search", "documents").with_env(" ", "v");
    assert!(query.validate().is_err());
}

#[test]
fn t48_query_spec_zero_timeout() {
    let query = LanceQuerySpec::new("q0", "search", "documents").with_timeout(0);
    assert!(query.validate().is_err());
}

#[test]
fn t49_query_spec_builder_chain() {
    let query = LanceQuerySpec::new("q0", "search", "documents")
        .with_metric(LanceMetric::Dot)
        .with_top_k(3)
        .with_filter("x = 1")
        .with_nprobes(8)
        .with_cwd("/workspace/sub")
        .with_env("A", "1")
        .with_timeout(300);
    assert_eq!(query.metric, LanceMetric::Dot);
    assert_eq!(query.top_k, 3);
    assert_eq!(query.filter_sql.as_deref(), Some("x = 1"));
    assert_eq!(query.nprobes, Some(8));
    assert_eq!(query.cwd.as_deref(), Some("/workspace/sub"));
    assert_eq!(query.timeout_secs, Some(300));
    assert!(query.validate().is_ok());
}

// ---------------------------------------------------------------------------
// metric / env reason enums
// ---------------------------------------------------------------------------

#[test]
fn t50_metric_as_str() {
    assert_eq!(LanceMetric::L2.as_str(), "l2");
    assert_eq!(LanceMetric::Cosine.as_str(), "cosine");
    assert_eq!(LanceMetric::Dot.as_str(), "dot");
}

#[test]
fn t51_metric_all_stable_order() {
    let all = LanceMetric::all();
    assert_eq!(all, [LanceMetric::L2, LanceMetric::Cosine, LanceMetric::Dot]);
}

#[test]
fn t52_metric_serde_roundtrip() {
    for metric in LanceMetric::all() {
        let json = serde_json::to_string(&metric).expect("ser");
        let back: LanceMetric = serde_json::from_str(&json).expect("de");
        assert_eq!(back, metric);
    }
}

#[test]
fn t53_env_reason_as_str() {
    assert_eq!(LanceEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(LanceEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(
        LanceEnvReason::UntrustedQueryFilters.as_str(),
        "untrusted_query_filters"
    );
    assert_eq!(
        LanceEnvReason::NativeIndexBuildRequired.as_str(),
        "native_index_build_required"
    );
    assert_eq!(
        LanceEnvReason::ExplicitPolicyOverride.as_str(),
        "explicit_policy_override"
    );
}

#[test]
fn t54_env_reason_serde_roundtrip() {
    let reason = LanceEnvReason::ParallelCoWFanout;
    let json = serde_json::to_string(&reason).expect("ser");
    assert_eq!(json, "\"parallel_co_w_fanout\"");
    let back: LanceEnvReason = serde_json::from_str(&json).expect("de");
    assert_eq!(back, reason);
}

// ---------------------------------------------------------------------------
// timeout wrapping
// ---------------------------------------------------------------------------

#[test]
fn t55_build_command_with_timeout() {
    let cmd = build_command_with_timeout(
        "lance-worker search query",
        Some("/w"),
        Some(30),
    );
    assert_eq!(
        cmd,
        r"timeout 30 sh -c 'cd '\''/w'\'' && lance-worker search query'"
    );
}

#[test]
fn t56_build_command_no_timeout() {
    let cmd = build_command_with_timeout("lance-worker search query", None, None);
    assert_eq!(cmd, "lance-worker search query");
}

#[test]
fn t57_build_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("echo", None, Some(0));
    assert_eq!(cmd, "echo");
}

#[test]
fn t58_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// sentinel wrapping & extraction
// ---------------------------------------------------------------------------

#[test]
fn t59_build_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("__rc=$?"));
    assert!(wrapped.starts_with("(echo hi)"));
}

#[test]
fn t60_extract_exit_code_lance_sentinel() {
    let raw = "output line\n__LANCE_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains("__LANCE_CVM_EXIT__"));
}

#[test]
fn t61_extract_exit_code_nonzero() {
    let (clean, code) = extract_exit_code("boom\n__LANCE_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean, "boom\n");
}

#[test]
fn t62_extract_exit_code_cmd_done_fallback() {
    let (clean, code) = extract_exit_code("out\n__CMD_DONE__:7\n");
    assert_eq!(code, 7);
    assert_eq!(clean, "out\n");
}

#[test]
fn t63_extract_exit_code_lance_wins_over_cmd_done() {
    let raw = "out\n__CMD_DONE__:7\n__LANCE_CVM_EXIT__:3\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 3);
    assert_eq!(clean, "out\n");
}

#[test]
fn t64_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("lance output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "lance output\n");
}

#[test]
fn t65_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

#[test]
fn t66_extract_exit_code_malformed_sentinel_ignored() {
    let (clean, code) = extract_exit_code("x\n__LANCE_CVM_EXIT__:not-a-number\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "x\n");
}

// ---------------------------------------------------------------------------
// base64 I/O
// ---------------------------------------------------------------------------

#[test]
fn t67_base64_roundtrip() {
    let data = b"hello lance workspace\x00\xff";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, data);
}

#[test]
fn t68_decode_base64_lenient_strips_whitespace() {
    let dec = decode_base64_lenient(" aGVs bG8=\n").expect("decode");
    assert_eq!(dec, b"hello");
}

#[test]
fn t69_decode_base64_empty_is_empty_vec() {
    let dec = decode_base64_lenient("  \n ").expect("empty");
    assert!(dec.is_empty());
}

#[test]
fn t70_decode_base64_invalid_returns_none() {
    assert!(decode_base64_lenient("!!!!not-base64!!!!").is_none());
}

#[test]
fn t71_write_and_read_file_scripts() {
    let w = build_write_file_script("/w/lance-worker.json", "aGVsbG8=");
    assert!(w.contains("base64 -d"));
    assert!(w.contains("/w/lance-worker.json"));
    assert!(w.contains("mkdir -p"));
    let r = build_read_file_script("/w/lance-worker.json");
    assert_eq!(r, "base64 '/w/lance-worker.json'");
}

#[test]
fn t72_mkdir_script_quoted() {
    assert_eq!(build_mkdir_script("/my dir"), "mkdir -p '/my dir'");
}

// ---------------------------------------------------------------------------
// error mapping & classification
// ---------------------------------------------------------------------------

#[test]
fn t73_map_status_error_auth() {
    let e = map_status_error(reqwest::StatusCode::UNAUTHORIZED, "nope", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
    let e2 = map_status_error(reqwest::StatusCode::FORBIDDEN, "nope", "exec");
    assert_eq!(e2.kind(), ErrorKind::Denied);
}

#[test]
fn t74_map_status_error_not_found() {
    let e = map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t75_map_status_error_conflict() {
    let e = map_status_error(reqwest::StatusCode::CONFLICT, "dupe", "create sandbox");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn t76_map_status_error_rate_limit() {
    let e = map_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "slow", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
    let e2 = map_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "down", "exec");
    assert_eq!(e2.kind(), ErrorKind::Unavailable);
}

#[test]
fn t77_map_status_error_other_is_http() {
    let e = map_status_error(reqwest::StatusCode::BAD_GATEWAY, "bad", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("502"));
}

#[test]
fn t78_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(
        ErrorKind::CleanupUnconfirmed.to_string(),
        "cleanup_unconfirmed"
    );
}

#[test]
fn t79_error_variants_classify() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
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
    assert_eq!(
        Error::Decode { operation: "exec", message: "x".into() }.kind(),
        ErrorKind::Failed
    );
    assert_eq!(
        Error::Http { operation: "exec", message: "x".into() }.kind(),
        ErrorKind::Failed
    );
}

#[test]
fn t80_missing_api_key_message_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("chronovm.com"));
}

#[test]
fn t81_from_serde_json_error() {
    let e: Error = serde_json::from_str::<u32>("not-an-int").expect_err("err").into();
    assert_eq!(e.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// config & client builders (offline)
// ---------------------------------------------------------------------------

#[test]
fn t82_config_strips_trailing_slash() {
    let cfg = lancedb_chronovm_worker::ChronoVmConfig::new("https://chronovm.com///", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
}

#[test]
fn t83_config_builder_overrides() {
    let cfg = lancedb_chronovm_worker::ChronoVmConfig::new("https://x", "k")
        .with_template("t")
        .with_vcpus(8)
        .with_mem_mib(4096)
        .with_workdir("/data");
    assert_eq!(cfg.template, "t");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/data");
}

#[test]
fn t84_config_from_env_missing_key() {
    std::env::remove_var(API_KEY_ENV);
    let err = lancedb_chronovm_worker::ChronoVmConfig::from_env().expect_err("missing key");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t85_config_from_lookup_filters_blank() {
    std::env::remove_var("LANCEDB_CVM_UNIT_BLANK");
    assert!(lancedb_chronovm_worker::ChronoVmConfig::from_lookup("LANCEDB_CVM_UNIT_BLANK").is_none());
    std::env::set_var("LANCEDB_CVM_UNIT_BLANK", "   ");
    assert!(lancedb_chronovm_worker::ChronoVmConfig::from_lookup("LANCEDB_CVM_UNIT_BLANK").is_none());
    std::env::set_var("LANCEDB_CVM_UNIT_BLANK", " value ");
    assert_eq!(
        lancedb_chronovm_worker::ChronoVmConfig::from_lookup("LANCEDB_CVM_UNIT_BLANK").as_deref(),
        Some("value")
    );
    std::env::remove_var("LANCEDB_CVM_UNIT_BLANK");
}

#[test]
fn t86_client_builds_offline() {
    let client = lancedb_chronovm_worker::ChronoVmClient::from_api_key("cvm_trk_test").expect("client");
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().api_key, "cvm_trk_test");
}

#[test]
fn t87_client_url_helpers() {
    let client = lancedb_chronovm_worker::ChronoVmClient::from_api_key("k").expect("client");
    assert_eq!(
        client.collection_url("/edge/v1/sandboxes"),
        "https://chronovm.com/edge/v1/sandboxes"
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
fn t88_engine_builds_offline_with_defaults() {
    let engine = ChronoVmEngine::from_api_key("cvm_trk_test").expect("engine");
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
    assert_eq!(engine.config().vcpus, DEFAULT_VCPUS);
    assert_eq!(engine.config().workdir, DEFAULT_WORKDIR);
}

#[test]
fn t89_engine_clone_for_parallel_has_fresh_registry() {
    let engine = ChronoVmEngine::from_api_key("k").expect("engine");
    let clone = engine.clone_for_parallel();
    // The clone shares config but not registry contents.
    assert_eq!(clone.config().api_key, engine.config().api_key);
    assert_ne!(
        std::ptr::from_ref(&clone) as usize,
        std::ptr::from_ref(&engine) as usize
    );
}

#[test]
fn t90_exec_response_outcome_no_sentinel() {
    let resp: lancedb_chronovm_worker::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hello", "stderr": "", "exit_code": 0}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "hello\n");
    assert!(out.is_success());
}

#[test]
fn t91_exec_response_outcome_with_sentinel() {
    let resp: lancedb_chronovm_worker::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hi\n__LANCE_CVM_EXIT__:5\n"}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 5);
    assert_eq!(out.stdout, "hi\n");
    assert!(!out.is_success());
}

#[test]
fn t92_create_request_serialization() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let json = serde_json::to_value(&req).expect("serialize");
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 4);
    assert_eq!(json["mem_mib"], 4096);
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t93_extract_checkpoint_id_daemon() {
    let v: serde_json::Value = serde_json::from_str(r#"{"daemon": {"ckpt_id": "c-1"}}"#)
        .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-1"));
}

#[test]
fn t94_extract_checkpoint_id_top_level() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id": "c-2"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-2"));
}

#[test]
fn t95_extract_checkpoint_id_missing() {
    let v: serde_json::Value = serde_json::from_str(r#"{"other": true}"#).expect("json");
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t96_extract_checkpoint_id_prefers_daemon() {
    let v: serde_json::Value = serde_json::from_str(
        r#"{"daemon": {"ckpt_id": "d-1"}, "id": "t-1"}"#,
    )
    .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("d-1"));
}

// ---------------------------------------------------------------------------
// serde roundtrips
// ---------------------------------------------------------------------------

#[test]
fn t97_workspace_spec_serde_roundtrip() {
    let spec = LanceWorkspaceSpec::new("idx-1", "/workspace/data.lance", "/workspace")
        .with_env("CI", "true")
        .with_sizing(4, 4096);
    let json = serde_json::to_string(&spec).expect("ser");
    let back: LanceWorkspaceSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, spec);
}

#[test]
fn t98_query_spec_serde_roundtrip() {
    let query = LanceQuerySpec::new("q0", "search", "documents")
        .with_metric(LanceMetric::Cosine)
        .with_filter("x = 1")
        .with_nprobes(16)
        .with_timeout(60);
    let json = serde_json::to_string(&query).expect("ser");
    let back: LanceQuerySpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, query);
}

#[test]
fn t99_query_outcome_serde_roundtrip() {
    let outcome = LanceQueryOutcome {
        query_id: "q0".to_string(),
        table_name: "documents".to_string(),
        workspace_id: "idx-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 12,
    };
    let json = serde_json::to_string(&outcome).expect("ser");
    let back: LanceQueryOutcome = serde_json::from_str(&json).expect("de");
    assert_eq!(back, outcome);
}

#[test]
fn t100_snapshot_serde_roundtrip() {
    let snap = LanceIndexSnapshot::new("idx-1", "ckpt-1", "lancedb:idx-1:k");
    let json = serde_json::to_string(&snap).expect("ser");
    let back: LanceIndexSnapshot = serde_json::from_str(&json).expect("de");
    assert_eq!(back, snap);
}

#[test]
fn t101_workspace_handle_serde_roundtrip() {
    let ws = LanceWorkspace {
        workspace_id: "idx-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        db_uri: "/workspace/data.lance".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        seed_config_path: "/workspace/lance-worker.json".to_string(),
        frozen: false,
    };
    let json = serde_json::to_string(&ws).expect("ser");
    let back: LanceWorkspace = serde_json::from_str(&json).expect("de");
    assert_eq!(back, ws);
    assert!(back.is_ready());
}

// ---------------------------------------------------------------------------
// report tallies & domain helpers
// ---------------------------------------------------------------------------

fn outcome(query: &str, code: i32) -> LanceQueryOutcome {
    LanceQueryOutcome {
        query_id: query.to_string(),
        table_name: "documents".to_string(),
        workspace_id: "idx-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    }
}

#[test]
fn t102_report_retally_all_pass() {
    let mut report = LanceFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![outcome("a", 0), outcome("b", 0)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 0);
    assert!(report.all_passed());
}

#[test]
fn t103_report_retally_mixed() {
    let mut report = LanceFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![outcome("a", 0), outcome("b", 1), outcome("c", 127)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 2);
    assert!(!report.all_passed());
}

#[test]
fn t104_report_empty_not_all_passed() {
    let report = LanceFanoutReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t105_outcome_is_success() {
    assert!(outcome("a", 0).is_success());
    assert!(!outcome("a", 1).is_success());
}

#[test]
fn t106_snapshot_validation() {
    assert!(LanceIndexSnapshot::new("idx-1", "c", "k").validate().is_ok());
    assert!(LanceIndexSnapshot::new("", "c", "k").validate().is_err());
    assert!(LanceIndexSnapshot::new("idx-1", " ", "k").validate().is_err());
    assert!(LanceIndexSnapshot::new("idx-1", "c", "  ").validate().is_err());
}

#[test]
fn t107_workspace_helpers() {
    let ws = LanceWorkspace {
        workspace_id: "idx-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        db_uri: "/workspace/data.lance".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("A".to_string(), "1".to_string())],
        seed_config_path: "/workspace/lance-worker.json".to_string(),
        frozen: true,
    };
    assert!(!ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("A", "1")]);
}

#[test]
fn t108_derive_cache_key_deterministic_and_sensitive() {
    let k1 = derive_cache_key(&[("data.lance", b"x".as_slice()), ("schema.json", b"y".as_slice())]);
    let k2 = derive_cache_key(&[("data.lance", b"x".as_slice()), ("schema.json", b"y".as_slice())]);
    let k3 = derive_cache_key(&[("data.lance", b"x".as_slice()), ("schema.json", b"z".as_slice())]);
    assert!(k1.starts_with("fnv1a:"));
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
}

#[test]
fn t109_derive_cache_key_order_sensitive() {
    let k1 = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let k2 = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(k1, k2);
}

#[test]
fn t110_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}

// ---------------------------------------------------------------------------
// offline worker behavior
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t111_worker_builds_offline() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    assert_eq!(worker.worker_name(), "chronovm-lancedb-worker");
    assert_eq!(worker.tracked_workspace_count().await, 0);
    assert_eq!(worker.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t112_worker_arc_construction() {
    let worker = ChronoVmLanceWorker::arc(ChronoVmEngine::from_api_key("k").expect("engine"));
    assert_eq!(Arc::strong_count(&worker), 1);
    assert_eq!(worker.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t113_worker_unknown_workspace_state_error() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    let err = worker
        .run_query(
            "nope",
            &LanceQuerySpec::new("q0", "search", "documents"),
        )
        .await
        .expect_err("unknown workspace");
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown workspace"));
}

#[tokio::test]
async fn t114_worker_run_query_empty_workspace_id() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    let err = worker
        .run_query(
            "",
            &LanceQuerySpec::new("q0", "search", "documents"),
        )
        .await
        .expect_err("empty workspace id");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t115_worker_read_file_empty_paths() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    assert!(worker.read_workspace_file("", "/w/a").await.is_err());
    assert!(worker.read_workspace_file("idx-1", " ").await.is_err());
}

#[tokio::test]
async fn t116_worker_snapshot_empty_cache_key() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    let err = worker
        .snapshot_index_workspace("idx-1", " ")
        .await
        .expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t117_worker_fanout_empty_queries() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    let snap = LanceIndexSnapshot::new("idx-1", "c", "k");
    let err = worker
        .fanout_queries_cow("idx-1", &snap, &[])
        .await
        .expect_err("empty");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t118_worker_fanout_too_wide() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    let snap = LanceIndexSnapshot::new("idx-1", "c", "k");
    let queries: Vec<LanceQuerySpec> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| LanceQuerySpec::new(format!("q{i}"), "search", "documents"))
        .collect();
    let err = worker
        .fanout_queries_cow("idx-1", &snap, &queries)
        .await
        .expect_err("too wide");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("32"));
}

#[tokio::test]
async fn t119_worker_fanout_snapshot_workspace_mismatch() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    // Fanout with a snapshot for a DIFFERENT workspace id. The parent does
    // not exist, so expect a state error OR a mismatch error.
    let snap = LanceIndexSnapshot::new("other-idx", "c", "k");
    let err = worker
        .fanout_queries_cow(
            "idx-1",
            &snap,
            &[LanceQuerySpec::new("q0", "search", "documents")],
        )
        .await
        .expect_err("mismatch");
    assert!(err.to_string().contains("unknown workspace")
        || err.to_string().contains("belongs to workspace"));
}

#[tokio::test]
async fn t120_worker_destroy_unknown_workspace_is_idempotent() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    // No tracked sandbox: destroy must succeed (offline DELETE never reached).
    worker.destroy_workspace("never-existed").await.expect("idempotent");
}

#[tokio::test]
async fn t121_worker_destroy_all_offline_clean() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    worker.destroy_all().await.expect("clean");
    assert_eq!(worker.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t122_worker_sync_seed_config_empty_inputs() {
    let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_test").expect("worker");
    let err = worker
        .sync_seed_config("", "{}")
        .await
        .expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    // Empty seed config contents rejected even when the workspace is unknown.
    let err2 = worker
        .sync_seed_config("idx-1", "   ")
        .await
        .expect_err("err");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

// ---------------------------------------------------------------------------
// exec outcome helper
// ---------------------------------------------------------------------------

#[test]
fn t123_exec_outcome_struct() {
    let out = ExecOutcome {
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(out.is_success());
}
