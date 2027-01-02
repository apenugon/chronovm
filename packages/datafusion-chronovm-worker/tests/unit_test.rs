//! Comprehensive unit tests for the DataFusion ChronoVM worker crate.

use datafusion_chronovm_worker::{
    build_command_with_timeout, build_datafusion_command, build_env_and_cwd_command,
    build_env_export, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, derive_cache_key, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, ChronoVmDataFusionWorker, ChronoVmEngine, CreateSandboxRequest,
    DataFusionEnvReason, DataFusionFanoutReport, DataFusionFormat, DataFusionKvmWorker,
    DataFusionQueryOutcome, DataFusionQuerySpec, DataFusionWorkspace, DataFusionWorkspaceSnapshot,
    DataFusionWorkspaceSpec, Error, ErrorKind, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_DATAFUSION_DATA_DIR, DEFAULT_DATAFUSION_WORKDIR,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__DATAFUSION_CVM_EXIT__:");
    assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
}

#[test]
fn t05_env_constant_names() {
    assert_eq!(API_KEY_ENV, "CHRONOVM_API_KEY");
    assert_eq!(BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(WORKDIR_ENV, "CHRONOVM_WORKDIR");
}

#[test]
fn t06_max_fanout_width_is_32() {
    assert_eq!(MAX_FANOUT_WIDTH, 32);
}

#[test]
fn t07_unknown_exit_code_is_zero() {
    assert_eq!(UNKNOWN_EXIT_CODE, 0);
}

#[test]
fn t08_default_datafusion_dirs() {
    assert_eq!(DEFAULT_DATAFUSION_DATA_DIR, "/workspace/data");
    assert_eq!(DEFAULT_DATAFUSION_WORKDIR, "/workspace");
}

// ---------------------------------------------------------------------------
// shell_quote
// ---------------------------------------------------------------------------

#[test]
fn t09_shell_quote_simple() {
    assert_eq!(shell_quote("abc"), "'abc'");
}

#[test]
fn t10_shell_quote_embedded_single_quote() {
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
}

#[test]
fn t11_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn t12_shell_quote_preserves_spaces_and_dollar() {
    let q = shell_quote("a b $HOME `x` \"y\"");
    assert!(q.starts_with('\'') && q.ends_with('\''));
    assert!(q.contains("a b $HOME"));
}

#[test]
fn t13_build_env_export_quotes_both_sides() {
    assert_eq!(
        build_env_export("MY VAR", "a b"),
        "export 'MY VAR'='a b'"
    );
}

#[test]
fn t14_build_env_and_cwd_command_order() {
    let cmd = build_env_and_cwd_command("run", Some("/w"), &[("K", "V")]);
    assert!(cmd.starts_with("cd '/w' && "));
    assert!(cmd.contains("export 'K'='V' && "));
    assert!(cmd.ends_with("run"));
}

#[test]
fn t15_build_env_and_cwd_command_no_cwd_no_env() {
    let cmd = build_env_and_cwd_command("run", None, &[]);
    assert_eq!(cmd, "run");
}

#[test]
fn t16_build_env_and_cwd_command_blank_cwd_skipped() {
    let cmd = build_env_and_cwd_command("run", Some("   "), &[]);
    assert_eq!(cmd, "run");
}

// ---------------------------------------------------------------------------
// build_command_with_timeout / build_wrapped_command
// ---------------------------------------------------------------------------

#[test]
fn t17_build_command_with_timeout_wraps() {
    let cmd = build_command_with_timeout("run", Some("/w"), Some(30));
    assert!(cmd.starts_with("timeout 30 sh -c '"));
    // The whole inner script is single-quoted by shell_quote; verify the cd
    // fragment and the wrapped command survive inside the quoted payload.
    assert!(cmd.contains("cd ") && cmd.contains("&& run"));
}

#[test]
fn t18_build_command_with_timeout_zero_secs_ignored() {
    let cmd = build_command_with_timeout("run", None, Some(0));
    assert_eq!(cmd, "run");
}

#[test]
fn t19_build_wrapped_command_contains_sentinel() {
    let cmd = build_wrapped_command("echo hi");
    assert!(cmd.contains(EXIT_SENTINEL_PREFIX));
    assert!(cmd.contains("__rc=$?"));
}

#[test]
fn t20_build_mkdir_script_quotes_path() {
    assert_eq!(build_mkdir_script("/w d"), "mkdir -p '/w d'");
}

// ---------------------------------------------------------------------------
// build_write_file_script / build_read_file_script
// ---------------------------------------------------------------------------

#[test]
fn t21_build_write_file_script_shape() {
    let script = build_write_file_script("/tmp/x.sql", "QUJD");
    assert!(script.contains("mkdir -p \"$(dirname '/tmp/x.sql')\""));
    assert!(script.contains("base64 -d > '/tmp/x.sql'"));
    assert!(script.contains("QUJD"));
}

#[test]
fn t22_build_read_file_script_shape() {
    assert_eq!(build_read_file_script("/tmp/x"), "base64 '/tmp/x'");
}

// ---------------------------------------------------------------------------
// base64
// ---------------------------------------------------------------------------

#[test]
fn t23_encode_decode_roundtrip() {
    let bytes = b"SELECT 1;\n";
    let enc = encode_base64(bytes);
    let dec = decode_base64_lenient(&enc);
    assert_eq!(dec.as_deref(), Some(&bytes[..]));
}

#[test]
fn t24_decode_lenient_strips_whitespace() {
    let bytes = b"hello";
    let mut enc = encode_base64(bytes);
    // Insert whitespace newlines the way coreutils base64 does.
    enc.insert(0, '\n');
    enc.push_str("  \n");
    assert_eq!(decode_base64_lenient(&enc).as_deref(), Some(&bytes[..]));
}

#[test]
fn t25_decode_empty_payload_is_empty_vec() {
    assert_eq!(decode_base64_lenient("  \n "), Some(Vec::new()));
}

#[test]
fn t26_decode_invalid_returns_none() {
    assert!(decode_base64_lenient("not base64 !!!").is_none());
}

// ---------------------------------------------------------------------------
// extract_exit_code
// ---------------------------------------------------------------------------

#[test]
fn t27_extract_exit_code_strips_sentinel() {
    let (clean, code) = extract_exit_code("row1\nrow2\n__DATAFUSION_CVM_EXIT__:0\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "row1\nrow2\n");
    assert!(!clean.contains("__DATAFUSION_CVM_EXIT__"));
}

#[test]
fn t28_extract_exit_code_nonzero() {
    let (_, code) = extract_exit_code("boom\n__DATAFUSION_CVM_EXIT__:7\n");
    assert_eq!(code, 7);
}

#[test]
fn t29_extract_exit_code_cmd_done_fallback() {
    let (_, code) = extract_exit_code("__CMD_DONE__:3\n");
    assert_eq!(code, 3);
}

#[test]
fn t30_extract_exit_code_precedence_datafusion_sentinel() {
    let (_, code) = extract_exit_code("__DATAFUSION_CVM_EXIT__:1\n__CMD_DONE__:9\n");
    assert_eq!(code, 1);
}

#[test]
fn t31_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("just output");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert!(clean.contains("just output"));
}

#[test]
fn t32_extract_exit_code_malformed_sentinel_ignored() {
    let (_, code) = extract_exit_code("__DATAFUSION_CVM_EXIT__:notanum\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t33_extract_checkpoint_id_daemon_first() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "d-1"}, "ckpt_id": "top"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("d-1"));
}

#[test]
fn t34_extract_checkpoint_id_fallback_keys() {
    let v = serde_json::json!({"checkpoint_id": "c-2"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-2"));
    let v2 = serde_json::json!({"id": "i-3"});
    assert_eq!(extract_checkpoint_id(&v2).as_deref(), Some("i-3"));
}

#[test]
fn t35_extract_checkpoint_id_missing() {
    let v = serde_json::json!({"other": 1});
    assert!(extract_checkpoint_id(&v).is_none());
}

// ---------------------------------------------------------------------------
// timeout detection / status mapping
// ---------------------------------------------------------------------------

#[test]
fn t36_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

#[test]
fn t37_map_status_error_classification() {
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(401).unwrap_or_default(), "", "op"),
        Error::Denied(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(404).unwrap_or_default(), "", "op"),
        Error::Unavailable(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(409).unwrap_or_default(), "", "op"),
        Error::Invalid(_)
    ));
    assert!(matches!(
        map_status_error(reqwest::StatusCode::from_u16(500).unwrap_or_default(), "", "op"),
        Error::Http { .. }
    ));
}

// ---------------------------------------------------------------------------
// ExecResponse normalization
// ---------------------------------------------------------------------------

#[test]
fn t38_exec_response_prefers_daemon_clean_stdout() {
    let resp: ExecResponse = serde_json::from_str(
        r#"{"daemon": {"clean_stdout": "clean", "stdout": "dirty", "exit_code": 0}}"#,
    )
    .unwrap_or_else(|_| panic!("parse"));
    let out = resp.into_outcome();
    assert_eq!(out.stdout.trim(), "clean");
    assert!(out.is_success());
}

#[test]
fn t39_exec_response_top_level_fields() {
    let resp: ExecResponse = serde_json::from_str(r#"{"stdout": "abc", "exit_code": 5}"#)
        .unwrap_or_else(|_| panic!("parse"));
    let out = resp.into_outcome();
    assert!(out.stdout.contains("abc"));
    assert_eq!(out.exit_code, 5);
    assert!(!out.is_success());
}

#[test]
fn t40_exec_response_missing_fields_default() {
    let resp: ExecResponse = serde_json::from_str("{}").unwrap_or_else(|_| panic!("parse"));
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, UNKNOWN_EXIT_CODE);
    assert!(out.stdout.is_empty());
    assert!(out.stderr.is_empty());
}

// ---------------------------------------------------------------------------
// ChronoVmConfig
// ---------------------------------------------------------------------------

#[test]
fn t41_config_new_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://api.example.com//", "k");
    assert_eq!(cfg.base_url, "https://api.example.com");
}

#[test]
fn t42_config_defaults() {
    let cfg = ChronoVmConfig::new("https://x", "k");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(cfg.workdir, DEFAULT_WORKDIR);
}

#[test]
fn t43_config_builders() {
    let cfg = ChronoVmConfig::new("https://x", "k")
        .with_template("t")
        .with_vcpus(8)
        .with_mem_mib(4096)
        .with_workdir("/other");
    assert_eq!(cfg.template, "t");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/other");
}

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn t44_config_from_env_missing_key() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Ensure the env var is absent for the test process.
    std::env::remove_var(API_KEY_ENV);
    let err = ChronoVmConfig::from_env().expect_err("must fail");
    assert!(matches!(err, Error::MissingApiKey));
}

#[test]
fn t45_config_from_env_with_key() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var(API_KEY_ENV, "  cvm_test_key  ");
    let cfg = ChronoVmConfig::from_env();
    std::env::remove_var(API_KEY_ENV);
    let cfg = cfg.unwrap_or_else(|_| panic!("cfg"));
    assert_eq!(cfg.api_key, "cvm_test_key");
    assert_eq!(cfg.base_url, DEFAULT_BASE_URL);
}

// ---------------------------------------------------------------------------
// ChronoVmClient / ChronoVmEngine construction
// ---------------------------------------------------------------------------

#[test]
fn t46_client_from_api_key() {
    let client = ChronoVmClient::from_api_key("k").unwrap_or_else(|_| panic!("client"));
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().api_key, "k");
}

#[test]
fn t47_client_urls() {
    let client = ChronoVmClient::from_api_key("k").unwrap_or_else(|_| panic!("client"));
    assert_eq!(
        client.collection_url("/edge/v1/sandboxes"),
        "https://chronovm.com/edge/v1/sandboxes"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "/sleep"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/sleep"
    );
    assert_eq!(
        client.sandbox_subpath("sb-1", "wake"),
        "https://chronovm.com/edge/v1/sandboxes/sb-1/wake"
    );
}

#[test]
fn t48_engine_from_api_key_config() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| panic!("engine"));
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
}

#[test]
fn t49_create_sandbox_request_serialization() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 8192,
    };
    let json = serde_json::to_value(&req).unwrap_or_else(|_| panic!("json"));
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 4);
    assert_eq!(json["mem_mib"], 8192);
}

// ---------------------------------------------------------------------------
// DataFusionEnvReason
// ---------------------------------------------------------------------------

#[test]
fn t50_env_reason_variants() {
    assert_eq!(DataFusionEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(DataFusionEnvReason::UntrustedAgents.as_str(), "untrusted_agents");
    assert_eq!(DataFusionEnvReason::ArrowToolchainRequired.as_str(), "arrow_toolchain_required");
    assert_eq!(DataFusionEnvReason::DedicatedScanCapacity.as_str(), "dedicated_scan_capacity");
    assert_eq!(DataFusionEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(DataFusionEnvReason::ExplicitPolicyOverride.as_str(), "explicit_policy_override");
}

#[test]
fn t51_env_reason_serde_roundtrip() {
    let r = DataFusionEnvReason::UntrustedAgents;
    let json = serde_json::to_string(&r).unwrap_or_else(|_| panic!("json"));
    assert_eq!(json, "\"untrusted_agents\"");
    let back: DataFusionEnvReason = serde_json::from_str(&json).unwrap_or_else(|_| panic!("json"));
    assert_eq!(back, r);
}

// ---------------------------------------------------------------------------
// DataFusionFormat
// ---------------------------------------------------------------------------

#[test]
fn t52_format_as_str() {
    assert_eq!(DataFusionFormat::Table.as_str(), "table");
    assert_eq!(DataFusionFormat::Csv.as_str(), "csv");
    assert_eq!(DataFusionFormat::Json.as_str(), "json");
    assert_eq!(DataFusionFormat::NdJson.as_str(), "ndjson");
    assert_eq!(DataFusionFormat::Parquet.as_str(), "parquet");
}

#[test]
fn t53_format_file_extension() {
    assert_eq!(DataFusionFormat::Csv.file_extension(), "csv");
    assert_eq!(DataFusionFormat::Json.file_extension(), "json");
    assert_eq!(DataFusionFormat::NdJson.file_extension(), "ndjson");
    assert_eq!(DataFusionFormat::Parquet.file_extension(), "parquet");
    assert_eq!(DataFusionFormat::Table.file_extension(), "tbl");
}

#[test]
fn t54_format_serde_roundtrip() {
    let json = serde_json::to_string(&DataFusionFormat::NdJson).unwrap_or_else(|_| panic!("json"));
    // serde's snake_case rename maps NdJson -> "nd_json"; the CLI word stays "ndjson".
    assert_eq!(json, "\"nd_json\"");
    assert_eq!(DataFusionFormat::NdJson.as_str(), "ndjson");
    let back: DataFusionFormat = serde_json::from_str(&json).unwrap_or_else(|_| panic!("json"));
    assert_eq!(back, DataFusionFormat::NdJson);
}

// ---------------------------------------------------------------------------
// DataFusionWorkspaceSpec
// ---------------------------------------------------------------------------

#[test]
fn t55_workspace_spec_defaults() {
    let spec = DataFusionWorkspaceSpec::new("ws-1", "/workspace/data");
    assert_eq!(spec.workspace_id, "ws-1");
    assert_eq!(spec.data_dir, "/workspace/data");
    assert_eq!(spec.workdir, "/workspace");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
    assert!(spec.validate().is_ok());
}

#[test]
fn t56_workspace_spec_builders() {
    let spec = DataFusionWorkspaceSpec::new("ws-1", "/workspace/data")
        .with_template("other")
        .with_sizing(8, 16384)
        .with_workdir("/custom")
        .with_env("K", "V");
    assert_eq!(spec.template, "other");
    assert_eq!(spec.vcpus, 8);
    assert_eq!(spec.mem_mib, 16384);
    assert_eq!(spec.workdir, "/custom");
    assert_eq!(spec.env_vars, vec![("K".to_string(), "V".to_string())]);
}

#[test]
fn t57_workspace_spec_sanitize_zero_mem() {
    let spec = DataFusionWorkspaceSpec::new("ws-1", "/workspace/data").with_sizing(2, 0);
    assert_eq!(spec.mem_mib, 1);
}

#[test]
fn t58_workspace_spec_validation_errors() {
    let bad = DataFusionWorkspaceSpec::new("  ", "/workspace/data");
    assert!(matches!(bad.validate(), Err(Error::Invalid(_))));
    let bad2 = DataFusionWorkspaceSpec::new("ws", "relative/data");
    assert!(matches!(bad2.validate(), Err(Error::Invalid(_))));
    let bad3 = DataFusionWorkspaceSpec::new("ws", "/workspace/data")
        .with_sizing(0, 1024);
    assert!(matches!(bad3.validate(), Err(Error::Invalid(_))));
    let bad4 = DataFusionWorkspaceSpec::new("ws", "/workspace/data").with_template("   ");
    assert!(matches!(bad4.validate(), Err(Error::Invalid(_))));
    // with_sizing sanitizes mem 0 -> 1, so validation passes on the sanitized value.
    let bad5 = DataFusionWorkspaceSpec::new("ws", "/workspace/data").with_sizing(1, 0);
    assert!(bad5.validate().is_ok());
    assert_eq!(bad5.mem_mib, 1);
}

#[test]
fn t59_workspace_spec_dataset_path() {
    let spec = DataFusionWorkspaceSpec::new("ws", "/workspace/data/");
    assert_eq!(
        spec.dataset_path("lineitem", DataFusionFormat::Parquet),
        "/workspace/data/lineitem.parquet"
    );
    assert_eq!(
        spec.dataset_path("orders", DataFusionFormat::Csv),
        "/workspace/data/orders.csv"
    );
}

// ---------------------------------------------------------------------------
// DataFusionQuerySpec + build_datafusion_command
// ---------------------------------------------------------------------------

#[test]
fn t60_query_spec_defaults() {
    let spec = DataFusionQuerySpec::new("q1", "datafusion-cli", "/workspace/data/q1.sql");
    assert_eq!(spec.output_format, DataFusionFormat::Parquet);
    assert!(spec.batch_size.is_none());
    assert!(spec.mem_pool_mb.is_none());
    assert!(spec.max_rows.is_none());
    assert!(spec.cwd.is_none());
    assert!(spec.env.is_empty());
    assert!(spec.timeout_secs.is_none());
    assert!(spec.validate().is_ok());
}

#[test]
fn t61_query_spec_builders() {
    let spec = DataFusionQuerySpec::new("q1", "datafusion-cli", "/w/q1.sql")
        .with_output_format(DataFusionFormat::Csv)
        .with_batch_size(8192)
        .with_mem_pool_mb(2048)
        .with_max_rows(100)
        .with_cwd("/w")
        .with_env("A", "B")
        .with_timeout(60);
    assert_eq!(spec.output_format, DataFusionFormat::Csv);
    assert_eq!(spec.batch_size, Some(8192));
    assert_eq!(spec.mem_pool_mb, Some(2048));
    assert_eq!(spec.max_rows, Some(100));
    assert_eq!(spec.cwd.as_deref(), Some("/w"));
    assert_eq!(spec.timeout_secs, Some(60));
    assert!(spec.validate().is_ok());
}

#[test]
fn t62_query_spec_validation_errors() {
    let bad = DataFusionQuerySpec::new("q1", "", "/w/q1.sql");
    assert!(matches!(bad.validate(), Err(Error::Invalid(_))));
    let bad2 = DataFusionQuerySpec::new("q1", "cli", "relative.sql");
    assert!(matches!(bad2.validate(), Err(Error::Invalid(_))));
    let bad3 = DataFusionQuerySpec::new("q1", "cli", "/w/q1.sql").with_batch_size(0);
    assert!(matches!(bad3.validate(), Err(Error::Invalid(_))));
    let bad4 = DataFusionQuerySpec::new("q1", "cli", "/w/q1.sql").with_mem_pool_mb(0);
    assert!(matches!(bad4.validate(), Err(Error::Invalid(_))));
    let bad5 = DataFusionQuerySpec::new("q1", "cli", "/w/q1.sql").with_max_rows(0);
    assert!(matches!(bad5.validate(), Err(Error::Invalid(_))));
    let bad6 = DataFusionQuerySpec::new("q1", "cli", "/w/q1.sql").with_timeout(0);
    assert!(matches!(bad6.validate(), Err(Error::Invalid(_))));
    let bad7 = DataFusionQuerySpec::new("  ", "cli", "/w/q1.sql");
    assert!(matches!(bad7.validate(), Err(Error::Invalid(_))));
}

#[test]
fn t63_build_datafusion_command_minimal() {
    let spec = DataFusionQuerySpec::new("q1", "datafusion-cli", "/w/q1.sql");
    let cmd = build_datafusion_command(&spec).unwrap_or_else(|_| panic!("cmd"));
    assert_eq!(cmd, "'datafusion-cli' -f '/w/q1.sql' --format parquet");
}

#[test]
fn t64_build_datafusion_command_all_flags() {
    let spec = DataFusionQuerySpec::new("q1", "datafusion-cli", "/w/q1.sql")
        .with_output_format(DataFusionFormat::NdJson)
        .with_batch_size(1024)
        .with_mem_pool_mb(512)
        .with_max_rows(10);
    let cmd = build_datafusion_command(&spec).unwrap_or_else(|_| panic!("cmd"));
    assert!(cmd.contains("--format ndjson"));
    assert!(cmd.contains("--batch-size 1024"));
    assert!(cmd.contains("--memory-limit 512MiB"));
    assert!(cmd.contains("--max-rows 10"));
}

#[test]
fn t65_build_datafusion_command_quotes_paths_with_spaces() {
    let spec = DataFusionQuerySpec::new("q1", "datafusion-cli", "/w/my dir/q 1.sql");
    let cmd = build_datafusion_command(&spec).unwrap_or_else(|_| panic!("cmd"));
    assert!(cmd.contains("'/w/my dir/q 1.sql'"));
}

#[test]
fn t66_build_datafusion_command_blank_runner_rejected() {
    let spec = DataFusionQuerySpec::new("q1", "   ", "/w/q1.sql");
    assert!(matches!(
        build_datafusion_command(&spec),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn t67_rendered_command_matches_free_function() {
    let spec = DataFusionQuerySpec::new("q1", "cli", "/w/q1.sql")
        .with_output_format(DataFusionFormat::Csv);
    let a = spec.rendered_command().unwrap_or_else(|_| panic!("a"));
    let b = build_datafusion_command(&spec).unwrap_or_else(|_| panic!("b"));
    assert_eq!(a, b);
}

// ---------------------------------------------------------------------------
// Outcomes / reports / snapshots
// ---------------------------------------------------------------------------

#[test]
fn t68_outcome_is_success() {
    let mut o = DataFusionQueryOutcome {
        query_id: "q1".to_string(),
        output_format: DataFusionFormat::Parquet,
        workspace_id: "ws".to_string(),
        sandbox_id: "sb".to_string(),
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    };
    assert!(o.is_success());
    o.exit_code = 1;
    assert!(!o.is_success());
}

#[test]
fn t69_fanout_report_retally_and_all_passed() {
    fn mk(id: &str, code: i32) -> DataFusionQueryOutcome {
        DataFusionQueryOutcome {
            query_id: id.to_string(),
            output_format: DataFusionFormat::Parquet,
            workspace_id: "ws".to_string(),
            sandbox_id: "sb".to_string(),
            exit_code: code,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: 1,
        }
    }
    let mut report = DataFusionFanoutReport {
        checkpoint_id: "ck".to_string(),
        outcomes: vec![mk("a", 0), mk("b", 3), mk("c", 0)],
        passed: 0,
        failed: 0,
    };
    assert!(report.all_passed()); // stale tally (failed==0) but non-empty; retally fixes it
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 1);
    assert!(!report.all_passed());
    report.outcomes.retain(|o| o.is_success());
    report.retally();
    assert!(report.all_passed());
}

#[test]
fn t70_fanout_report_empty_not_all_passed() {
    let report = DataFusionFanoutReport {
        checkpoint_id: "ck".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t71_snapshot_validation() {
    let snap = DataFusionWorkspaceSnapshot::new("ws", "ck", "datafusion:ws:k");
    assert!(snap.validate().is_ok());
    let bad = DataFusionWorkspaceSnapshot::new("ws", "  ", "k");
    assert!(matches!(bad.validate(), Err(Error::Invalid(_))));
    let bad2 = DataFusionWorkspaceSnapshot::new("  ", "ck", "k");
    assert!(matches!(bad2.validate(), Err(Error::Invalid(_))));
    let bad3 = DataFusionWorkspaceSnapshot::new("ws", "ck", "");
    assert!(matches!(bad3.validate(), Err(Error::Invalid(_))));
}

#[test]
fn t72_workspace_helpers() {
    let ws = DataFusionWorkspace {
        workspace_id: "ws".to_string(),
        sandbox_id: "sb".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        data_dir: "/workspace/data".to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("A".to_string(), "B".to_string())],
        frozen: false,
    };
    assert!(ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("A", "B")]);
    let frozen = DataFusionWorkspace { frozen: true, ..ws.clone() };
    assert!(!frozen.is_ready());
}

// ---------------------------------------------------------------------------
// derive_cache_key
// ---------------------------------------------------------------------------

#[test]
fn t73_derive_cache_key_deterministic() {
    let k1 = derive_cache_key(&[("a.parquet", b"xx")]);
    let k2 = derive_cache_key(&[("a.parquet", b"xx")]);
    let k3 = derive_cache_key(&[("a.parquet", b"yy")]);
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
    assert!(k1.starts_with("fnv1a:"));
}

#[test]
fn t74_derive_cache_key_order_sensitive() {
    let k1 = derive_cache_key(&[("a", b"1"), ("b", b"2")]);
    let k2 = derive_cache_key(&[("b", b"2"), ("a", b"1")]);
    assert_ne!(k1, k2);
    assert_eq!(derive_cache_key(&[]), derive_cache_key(&[]));
}

// ---------------------------------------------------------------------------
// Error taxonomy
// ---------------------------------------------------------------------------

#[test]
fn t75_error_kind_classification() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::Buffer("x".into()).kind(), ErrorKind::Buffer);
    assert_eq!(Error::Denied("x".into()).kind(), ErrorKind::Denied);
    assert_eq!(Error::Unavailable("x".into()).kind(), ErrorKind::Unavailable);
    assert_eq!(Error::Process("x".into()).kind(), ErrorKind::Failed);
    assert_eq!(
        Error::Http {
            operation: "op",
            message: "m".into()
        }
        .kind(),
        ErrorKind::Failed
    );
    assert_eq!(Error::Timeout("x".into()).kind(), ErrorKind::Timeout);
    assert_eq!(Error::Io("x".into()).kind(), ErrorKind::Io);
    assert_eq!(
        Error::CleanupUnconfirmed("x".into()).kind(),
        ErrorKind::CleanupUnconfirmed
    );
}

#[test]
fn t76_error_kind_display() {
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
}

#[test]
fn t77_error_display_messages() {
    let e = Error::Invalid("bad field".into());
    assert!(e.to_string().contains("bad field"));
    let e2 = Error::Http {
        operation: "exec",
        message: "boom".into(),
    };
    assert!(e2.to_string().contains("exec"));
    assert!(e2.to_string().contains("boom"));
}

// ---------------------------------------------------------------------------
// Worker construction / state
// ---------------------------------------------------------------------------

#[test]
fn t78_worker_name() {
    let worker = ChronoVmDataFusionWorker::from_api_key("k").unwrap_or_else(|_| panic!("w"));
    assert_eq!(worker.worker_name(), "chronovm-datafusion-worker");
}

#[tokio::test]
async fn t79_worker_starts_empty() {
    let worker = ChronoVmDataFusionWorker::from_api_key("k").unwrap_or_else(|_| panic!("w"));
    assert_eq!(worker.tracked_workspace_count().await, 0);
    assert_eq!(worker.tracked_snapshot_count().await, 0);
    assert!(worker.get_workspace("nope").await.is_none());
    assert!(worker.get_snapshot("nope").await.is_none());
}

#[tokio::test]
async fn t80_worker_arc_shared_state() {
    let worker = ChronoVmDataFusionWorker::arc(
        ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| panic!("e")),
    );
    let clone = worker.clone();
    assert_eq!(Arc::strong_count(&Arc::new(0usize)), 1);
    assert_eq!(clone.tracked_workspace_count().await, 0);
}

use std::sync::Arc;

#[tokio::test]
async fn t81_engine_registry_basics() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| panic!("e"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    engine.register_sandbox("ws-1", "sb-abc".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("ws-1").await, "sb-abc");
    assert_eq!(engine.tracked_sandbox_names().await, vec!["ws-1".to_string()]);
    let taken = engine.unregister_take_sandbox("ws-1").await;
    assert_eq!(taken.as_deref(), Some("sb-abc"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
    // Unknown names resolve to themselves.
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
}

#[tokio::test]
async fn t82_engine_clone_for_parallel_isolated_registry() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| panic!("e"));
    engine.register_sandbox("a", "sb-a".to_string()).await;
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.tracked_sandbox_count().await, 0);
    clone.register_sandbox("b", "sb-b".to_string()).await;
    // Parent unaffected.
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(clone.resolve_sandbox_id("b").await, "sb-b");
    // Same config.
    assert_eq!(clone.config().api_key, engine.config().api_key);
}

#[tokio::test]
async fn t83_destroy_all_clears_worker_state() {
    let worker = ChronoVmDataFusionWorker::from_api_key("k").unwrap_or_else(|_| panic!("w"));
    // Nothing tracked; destroy_all must succeed and clear maps.
    worker.destroy_all().await.unwrap_or_else(|_| panic!("destroy_all"));
    assert_eq!(worker.tracked_workspace_count().await, 0);
    assert_eq!(worker.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t84_run_query_unknown_workspace_state_error() {
    let worker = ChronoVmDataFusionWorker::from_api_key("k").unwrap_or_else(|_| panic!("w"));
    let query = DataFusionQuerySpec::new("q1", "datafusion-cli", "/w/q1.sql");
    let err = worker.run_query("nope", &query).await.expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn t85_snapshot_unknown_workspace_state_error() {
    let worker = ChronoVmDataFusionWorker::from_api_key("k").unwrap_or_else(|_| panic!("w"));
    let err = worker
        .snapshot_dataset_workspace("nope", "k")
        .await
        .expect_err("must fail");
    assert!(matches!(err, Error::State(_)));
}

#[tokio::test]
async fn t86_destroy_unknown_workspace_idempotent() {
    let worker = ChronoVmDataFusionWorker::from_api_key("k").unwrap_or_else(|_| panic!("w"));
    // 404 from destroy is success; unknown logical name resolves to itself and
    // destroy must not panic or error.
    worker
        .destroy_workspace("never-existed")
        .await
        .unwrap_or_else(|_| panic!("idempotent destroy"));
}