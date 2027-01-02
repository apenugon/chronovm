//! Comprehensive unit tests for the SurrealDB ChronoVM worker crate.

use surrealdb_chronovm_worker::{
    build_command_with_timeout, build_surreal_command, build_env_and_cwd_command,
    build_env_export, build_mkdir_script, build_read_file_script, build_wrapped_command,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, shell_quote, ChronoVmConfig,
    ChronoVmSurrealWorker, Error, ErrorKind, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_SURREAL_WORKDIR, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
    SurrealEnvReason, SurrealFanoutReport, SurrealKvmWorker, SurrealQueryOutcome,
    SurrealQuerySpec, SurrealStorageMode, SurrealWorkspace, SurrealWorkspaceSnapshot,
    SurrealWorkspaceSpec,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__SURREALDB_CVM_EXIT__:");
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

#[test]
fn t07_default_surreal_workdir() {
    assert_eq!(DEFAULT_SURREAL_WORKDIR, "/workspace");
}

// ---------------------------------------------------------------------------
// Shell quoting
// ---------------------------------------------------------------------------

#[test]
fn t10_shell_quote_simple() {
    assert_eq!(shell_quote("hello"), "'hello'");
}

#[test]
fn t11_shell_quote_empty() {
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn t12_shell_quote_spaces() {
    assert_eq!(shell_quote("a b c"), "'a b c'");
}

#[test]
fn t13_shell_quote_single_quote() {
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
}

#[test]
fn t14_shell_quote_dollar() {
    assert_eq!(shell_quote("$HOME"), "'$HOME'");
}

#[test]
fn t15_shell_quote_semicolons() {
    assert_eq!(shell_quote("a;rm -rf /"), "'a;rm -rf /'");
}

#[test]
fn t16_shell_quote_newline() {
    assert_eq!(shell_quote("a\nb"), "'a\nb'");
}

// ---------------------------------------------------------------------------
// Environment and command building
// ---------------------------------------------------------------------------

#[test]
fn t20_build_env_export_basic() {
    assert_eq!(build_env_export("FOO", "bar"), "export 'FOO'='bar'");
}

#[test]
fn t21_build_env_export_spaces() {
    assert_eq!(
        build_env_export("MSG", "hello world"),
        "export 'MSG'='hello world'"
    );
}

#[test]
fn t22_build_env_and_cwd_command_no_cwd() {
    let cmd = build_env_and_cwd_command("echo test", None, &[]);
    assert_eq!(cmd, "echo test");
}

#[test]
fn t23_build_env_and_cwd_command_with_cwd() {
    let cmd = build_env_and_cwd_command("echo test", Some("/tmp"), &[]);
    assert_eq!(cmd, "cd '/tmp' && echo test");
}

#[test]
fn t24_build_env_and_cwd_command_with_env() {
    let cmd = build_env_and_cwd_command("echo test", None, &[("A", "1")]);
    assert_eq!(cmd, "export 'A'='1' && echo test");
}

#[test]
fn t25_build_command_with_timeout_no_cwd() {
    let cmd = build_command_with_timeout("echo test", None, None);
    assert_eq!(cmd, "echo test");
}

#[test]
fn t26_build_command_with_timeout_with_cwd() {
    let cmd = build_command_with_timeout("echo test", Some("/tmp"), None);
    assert_eq!(cmd, "cd '/tmp' && echo test");
}

#[test]
fn t27_build_command_with_timeout_with_timeout() {
    let cmd = build_command_with_timeout("echo test", None, Some(30));
    assert_eq!(cmd, "timeout 30 sh -c 'echo test'");
}

#[test]
fn t28_build_wrapped_command() {
    let cmd = build_wrapped_command("echo hello");
    assert!(cmd.contains("__SURREALDB_CVM_EXIT__:"));
    assert!(cmd.contains("echo hello"));
}

#[test]
fn t29_build_mkdir_script() {
    assert_eq!(build_mkdir_script("/workspace"), "mkdir -p '/workspace'");
}

#[test]
fn t30_build_read_file_script() {
    assert_eq!(build_read_file_script("/tmp/file.txt"), "base64 '/tmp/file.txt'");
}

// ---------------------------------------------------------------------------
// Base64 and exit code extraction
// ---------------------------------------------------------------------------

#[test]
fn t40_encode_base64_empty() {
    assert_eq!(encode_base64(&[]), "");
}

#[test]
fn t41_encode_base64_simple() {
    assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
}

#[test]
fn t42_decode_base64_lenient_simple() {
    let result = decode_base64_lenient("aGVsbG8=");
    assert_eq!(result, Some(b"hello".to_vec()));
}

#[test]
fn t43_decode_base64_lenient_whitespace() {
    let result = decode_base64_lenient("aGVs bG8=");
    assert_eq!(result, Some(b"hello".to_vec()));
}

#[test]
fn t44_decode_base64_lenient_empty() {
    let result = decode_base64_lenient("");
    assert_eq!(result, Some(vec![]));
}

#[test]
fn t45_extract_exit_code_no_sentinel() {
    let (clean, code) = extract_exit_code("hello world\n");
    assert_eq!(clean, "hello world\n");
    assert_eq!(code, 0);
}

#[test]
fn t46_extract_exit_code_with_sentinel() {
    let (clean, code) = extract_exit_code("__SURREALDB_CVM_EXIT__:42\n");
    assert_eq!(clean, "");
    assert_eq!(code, 42);
}

#[test]
fn t47_extract_exit_code_mixed() {
    let (clean, code) = extract_exit_code("output\n__SURREALDB_CVM_EXIT__:1\n");
    assert_eq!(clean, "output\n");
    assert_eq!(code, 1);
}

#[test]
fn t48_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// SurrealEnvReason
// ---------------------------------------------------------------------------

#[test]
fn t50_env_reason_variants() {
    assert_eq!(SurrealEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
    assert_eq!(SurrealEnvReason::UntrustedAgentWorkloads.as_str(), "untrusted_agent_workloads");
    assert_eq!(SurrealEnvReason::NativeStorageRequired.as_str(), "native_storage_required");
    assert_eq!(SurrealEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(SurrealEnvReason::ExplicitPolicyOverride.as_str(), "explicit_policy_override");
}

// ---------------------------------------------------------------------------
// SurrealStorageMode
// ---------------------------------------------------------------------------

#[test]
fn t55_storage_mode_as_str() {
    assert_eq!(SurrealStorageMode::Memory.as_str(), "memory");
    assert_eq!(SurrealStorageMode::RocksDb.as_str(), "rocksdb");
    assert_eq!(SurrealStorageMode::SurrealKv.as_str(), "surrealkv");
}

#[test]
fn t56_storage_mode_cli_flag() {
    assert_eq!(SurrealStorageMode::Memory.cli_flag(), "memory");
    assert_eq!(SurrealStorageMode::RocksDb.cli_flag(), "rocksdb");
    assert_eq!(SurrealStorageMode::SurrealKv.cli_flag(), "surrealkv");
}

// ---------------------------------------------------------------------------
// SurrealWorkspaceSpec
// ---------------------------------------------------------------------------

#[test]
fn t60_workspace_spec_defaults() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "ns-1", "db-1", "/workspace");
    assert_eq!(spec.workspace_id, "ws-1");
    assert_eq!(spec.namespace, "ns-1");
    assert_eq!(spec.database, "db-1");
    assert_eq!(spec.storage_mode, SurrealStorageMode::Memory);
    assert_eq!(spec.workdir, "/workspace");
    assert_eq!(spec.template, "coding-agent");
    assert_eq!(spec.vcpus, 2);
    assert_eq!(spec.mem_mib, 2048);
    assert!(spec.env_vars.is_empty());
}

#[test]
fn t61_workspace_spec_validate_ok() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "ns-1", "db-1", "/workspace");
    assert!(spec.validate().is_ok());
}

#[test]
fn t62_workspace_spec_validate_empty_workspace_id() {
    let spec = SurrealWorkspaceSpec::new("", "ns-1", "db-1", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t63_workspace_spec_validate_empty_namespace() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "", "db-1", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t64_workspace_spec_validate_relative_workdir() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "ns-1", "db-1", "relative/path");
    assert!(spec.validate().is_err());
}

#[test]
fn t65_workspace_spec_with_storage_mode() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "ns-1", "db-1", "/workspace")
        .with_storage_mode(SurrealStorageMode::RocksDb);
    assert_eq!(spec.storage_mode, SurrealStorageMode::RocksDb);
}

#[test]
fn t66_workspace_spec_with_sizing() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "ns-1", "db-1", "/workspace")
        .with_sizing(8, 4096);
    assert_eq!(spec.vcpus, 8);
    assert_eq!(spec.mem_mib, 4096);
}

#[test]
fn t67_workspace_spec_with_env() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "ns-1", "db-1", "/workspace")
        .with_env("KEY1", "val1");
    assert_eq!(spec.env_vars.len(), 1);
    assert_eq!(spec.env_vars[0], ("KEY1".to_string(), "val1".to_string()));
}

#[test]
fn t68_workspace_spec_query_file_path() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "ns-1", "db-1", "/workspace");
    assert_eq!(spec.query_file_path(), "/workspace/query.surql");
}

#[test]
fn t69_workspace_spec_output_file_path() {
    let spec = SurrealWorkspaceSpec::new("ws-1", "ns-1", "db-1", "/workspace");
    assert_eq!(spec.output_file_path(), "/workspace/output.json");
}

// ---------------------------------------------------------------------------
// SurrealQuerySpec
// ---------------------------------------------------------------------------

#[test]
fn t70_query_spec_defaults() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "mem://", "ns", "db", "/tmp/q.surql");
    assert_eq!(spec.job_id, "job-1");
    assert_eq!(spec.runner_cmd, "surreal");
    assert_eq!(spec.endpoint, "mem://");
    assert_eq!(spec.namespace, "ns");
    assert_eq!(spec.database, "db");
    assert_eq!(spec.query_file, "/tmp/q.surql");
    assert!(!spec.json_output);
    assert!(spec.cwd.is_none());
    assert!(spec.env.is_empty());
    assert!(spec.timeout_secs.is_none());
}

#[test]
fn t71_query_spec_validate_ok() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "mem://", "ns", "db", "/tmp/q.surql");
    assert!(spec.validate().is_ok());
}

#[test]
fn t72_query_spec_validate_empty_job_id() {
    let spec = SurrealQuerySpec::new("", "surreal", "mem://", "ns", "db", "/tmp/q.surql");
    assert!(spec.validate().is_err());
}

#[test]
fn t73_query_spec_validate_empty_endpoint() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "", "ns", "db", "/tmp/q.surql");
    assert!(spec.validate().is_err());
}

#[test]
fn t74_query_spec_validate_zero_timeout() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "mem://", "ns", "db", "/tmp/q.surql")
        .with_timeout(0);
    assert!(spec.validate().is_err());
}

#[test]
fn t75_query_spec_with_json_output() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "mem://", "ns", "db", "/tmp/q.surql")
        .with_json_output(true);
    assert!(spec.json_output);
}

#[test]
fn t76_query_spec_with_cwd() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "mem://", "ns", "db", "/tmp/q.surql")
        .with_cwd("/tmp");
    assert_eq!(spec.cwd, Some("/tmp".to_string()));
}

#[test]
fn t77_query_spec_with_env() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "mem://", "ns", "db", "/tmp/q.surql")
        .with_env("KEY", "val");
    assert_eq!(spec.env.len(), 1);
}

// ---------------------------------------------------------------------------
// build_surreal_command
// ---------------------------------------------------------------------------

#[test]
fn t80_build_surreal_command_basic() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "mem://", "ns", "db", "/tmp/q.surql");
    let cmd = build_surreal_command(&spec).unwrap();
    assert!(cmd.contains("'surreal'"));
    assert!(cmd.contains("sql"));
    assert!(cmd.contains("--endpoint"));
    assert!(cmd.contains("'mem://'"));
    assert!(cmd.contains("--namespace"));
    assert!(cmd.contains("'ns'"));
    assert!(cmd.contains("--database"));
    assert!(cmd.contains("'db'"));
    assert!(cmd.contains("'/tmp/q.surql'"));
}

#[test]
fn t81_build_surreal_command_with_json() {
    let spec = SurrealQuerySpec::new("job-1", "surreal", "mem://", "ns", "db", "/tmp/q.surql")
        .with_json_output(true);
    let cmd = build_surreal_command(&spec).unwrap();
    assert!(cmd.contains("--json"));
}

#[test]
fn t82_build_surreal_command_empty_runner() {
    let spec = SurrealQuerySpec::new("job-1", "", "mem://", "ns", "db", "/tmp/q.surql");
    let result = build_surreal_command(&spec);
    assert!(result.is_err());
}

#[test]
fn t83_build_surreal_command_quoted_args() {
    let spec = SurrealQuerySpec::new(
        "job-1",
        "surreal",
        "mem://",
        "test ns",
        "test db",
        "/tmp/my query.surql",
    );
    let cmd = build_surreal_command(&spec).unwrap();
    assert!(cmd.contains("'test ns'"));
    assert!(cmd.contains("'test db'"));
    assert!(cmd.contains("'/tmp/my query.surql'"));
}

// ---------------------------------------------------------------------------
// SurrealQueryOutcome
// ---------------------------------------------------------------------------

#[test]
fn t90_query_outcome_is_success() {
    let outcome = SurrealQueryOutcome {
        job_id: "j1".to_string(),
        namespace: "ns".to_string(),
        database: "db".to_string(),
        workspace_id: "ws".to_string(),
        sandbox_id: "sb".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: "".to_string(),
        duration_ms: 100,
    };
    assert!(outcome.is_success());
}

#[test]
fn t91_query_outcome_is_failure() {
    let outcome = SurrealQueryOutcome {
        job_id: "j1".to_string(),
        namespace: "ns".to_string(),
        database: "db".to_string(),
        workspace_id: "ws".to_string(),
        sandbox_id: "sb".to_string(),
        exit_code: 1,
        stdout: "".to_string(),
        stderr: "error".to_string(),
        duration_ms: 100,
    };
    assert!(!outcome.is_success());
}

// ---------------------------------------------------------------------------
// SurrealFanoutReport
// ---------------------------------------------------------------------------

#[test]
fn t95_fanout_report_all_passed() {
    let report = SurrealFanoutReport {
        checkpoint_id: "ckpt".to_string(),
        outcomes: vec![
            SurrealQueryOutcome {
                job_id: "j1".to_string(),
                namespace: "ns".to_string(),
                database: "db".to_string(),
                workspace_id: "ws".to_string(),
                sandbox_id: "sb1".to_string(),
                exit_code: 0,
                stdout: "ok".to_string(),
                stderr: "".to_string(),
                duration_ms: 10,
            },
            SurrealQueryOutcome {
                job_id: "j2".to_string(),
                namespace: "ns".to_string(),
                database: "db".to_string(),
                workspace_id: "ws".to_string(),
                sandbox_id: "sb2".to_string(),
                exit_code: 0,
                stdout: "ok".to_string(),
                stderr: "".to_string(),
                duration_ms: 12,
            },
        ],
        passed: 2,
        failed: 0,
    };
    assert!(report.all_passed());
}

#[test]
fn t96_fanout_report_not_all_passed() {
    let report = SurrealFanoutReport {
        checkpoint_id: "ckpt".to_string(),
        outcomes: vec![
            SurrealQueryOutcome {
                job_id: "j1".to_string(),
                namespace: "ns".to_string(),
                database: "db".to_string(),
                workspace_id: "ws".to_string(),
                sandbox_id: "sb1".to_string(),
                exit_code: 0,
                stdout: "ok".to_string(),
                stderr: "".to_string(),
                duration_ms: 10,
            },
            SurrealQueryOutcome {
                job_id: "j2".to_string(),
                namespace: "ns".to_string(),
                database: "db".to_string(),
                workspace_id: "ws".to_string(),
                sandbox_id: "sb2".to_string(),
                exit_code: 1,
                stdout: "".to_string(),
                stderr: "error".to_string(),
                duration_ms: 12,
            },
        ],
        passed: 1,
        failed: 1,
    };
    assert!(!report.all_passed());
}

#[test]
fn t97_fanout_report_retally() {
    let mut report = SurrealFanoutReport {
        checkpoint_id: "ckpt".to_string(),
        outcomes: vec![
            SurrealQueryOutcome {
                job_id: "j1".to_string(),
                namespace: "ns".to_string(),
                database: "db".to_string(),
                workspace_id: "ws".to_string(),
                sandbox_id: "sb1".to_string(),
                exit_code: 0,
                stdout: "ok".to_string(),
                stderr: "".to_string(),
                duration_ms: 10,
            },
            SurrealQueryOutcome {
                job_id: "j2".to_string(),
                namespace: "ns".to_string(),
                database: "db".to_string(),
                workspace_id: "ws".to_string(),
                sandbox_id: "sb2".to_string(),
                exit_code: 1,
                stdout: "".to_string(),
                stderr: "error".to_string(),
                duration_ms: 12,
            },
        ],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 1);
}

#[test]
fn t98_fanout_report_empty() {
    let report = SurrealFanoutReport {
        checkpoint_id: "ckpt".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

// ---------------------------------------------------------------------------
// SurrealWorkspace
// ---------------------------------------------------------------------------

#[test]
fn t100_workspace_is_ready() {
    let ws = SurrealWorkspace {
        workspace_id: "ws".to_string(),
        namespace: "ns".to_string(),
        database: "db".to_string(),
        storage_mode: SurrealStorageMode::Memory,
        sandbox_id: "sb".to_string(),
        template: "coding-agent".to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        frozen: false,
    };
    assert!(ws.is_ready());
}

#[test]
fn t101_workspace_frozen() {
    let ws = SurrealWorkspace {
        workspace_id: "ws".to_string(),
        namespace: "ns".to_string(),
        database: "db".to_string(),
        storage_mode: SurrealStorageMode::Memory,
        sandbox_id: "sb".to_string(),
        template: "coding-agent".to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        frozen: true,
    };
    assert!(!ws.is_ready());
}

#[test]
fn t102_workspace_env_pairs() {
    let ws = SurrealWorkspace {
        workspace_id: "ws".to_string(),
        namespace: "ns".to_string(),
        database: "db".to_string(),
        storage_mode: SurrealStorageMode::Memory,
        sandbox_id: "sb".to_string(),
        template: "coding-agent".to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![
            ("A".to_string(), "1".to_string()),
            ("B".to_string(), "2".to_string()),
        ],
        frozen: false,
    };
    let pairs = ws.env_pairs();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0], ("A", "1"));
    assert_eq!(pairs[1], ("B", "2"));
}

// ---------------------------------------------------------------------------
// SurrealWorkspaceSnapshot
// ---------------------------------------------------------------------------

#[test]
fn t105_snapshot_validate_ok() {
    let snap = SurrealWorkspaceSnapshot::new("ws", "ns", "db", "ckpt", "key");
    assert!(snap.validate().is_ok());
}

#[test]
fn t106_snapshot_validate_empty_workspace_id() {
    let snap = SurrealWorkspaceSnapshot::new("", "ns", "db", "ckpt", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t107_snapshot_validate_empty_namespace() {
    let snap = SurrealWorkspaceSnapshot::new("ws", "", "db", "ckpt", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t108_snapshot_validate_empty_database() {
    let snap = SurrealWorkspaceSnapshot::new("ws", "ns", "", "ckpt", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t109_snapshot_validate_empty_checkpoint_id() {
    let snap = SurrealWorkspaceSnapshot::new("ws", "ns", "db", "", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t110_snapshot_validate_empty_cache_key() {
    let snap = SurrealWorkspaceSnapshot::new("ws", "ns", "db", "ckpt", "");
    assert!(snap.validate().is_err());
}

// ---------------------------------------------------------------------------
// derive_cache_key
// ---------------------------------------------------------------------------

#[test]
fn t115_derive_cache_key_deterministic() {
    let k1 = derive_cache_key(&[("q.surql", b"CREATE x;".as_slice())]);
    let k2 = derive_cache_key(&[("q.surql", b"CREATE x;".as_slice())]);
    assert_eq!(k1, k2);
}

#[test]
fn t116_derive_cache_key_different() {
    let k1 = derive_cache_key(&[("q.surql", b"CREATE x;".as_slice())]);
    let k2 = derive_cache_key(&[("q.surql", b"CREATE y;".as_slice())]);
    assert_ne!(k1, k2);
}

#[test]
fn t117_derive_cache_key_multi_file() {
    let k = derive_cache_key(&[
        ("a.surql", b"SELECT * FROM x;".as_slice()),
        ("b.surql", b"DELETE FROM y;".as_slice()),
    ]);
    assert!(k.starts_with("fnv1a:"));
}

// ---------------------------------------------------------------------------
// Error types
// ---------------------------------------------------------------------------

#[test]
fn t120_error_kind_classification() {
    let err = Error::Invalid("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Invalid);

    let err = Error::Buffer("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Buffer);

    let err = Error::Denied("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Denied);

    let err = Error::Unavailable("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Unavailable);

    let err = Error::Process("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Failed);

    let err = Error::Timeout("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Timeout);

    let err = Error::Io("test".to_string());
    assert_eq!(err.kind(), ErrorKind::Io);

    let err = Error::CleanupUnconfirmed("test".to_string());
    assert_eq!(err.kind(), ErrorKind::CleanupUnconfirmed);
}

#[test]
fn t121_error_kind_display() {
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
fn t122_missing_api_key_error() {
    let err = Error::MissingApiKey;
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

// ---------------------------------------------------------------------------
// ChronoVmConfig
// ---------------------------------------------------------------------------

#[test]
fn t130_config_basic() {
    let cfg = ChronoVmConfig::new("https://test.com", "key");
    assert_eq!(cfg.base_url, "https://test.com");
    assert_eq!(cfg.api_key, "key");
    assert_eq!(cfg.template, "coding-agent");
}

#[test]
fn t131_config_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://test.com/", "key");
    assert_eq!(cfg.base_url, "https://test.com");
}

#[test]
fn t132_config_with_template() {
    let cfg = ChronoVmConfig::new("https://test.com", "key").with_template("custom");
    assert_eq!(cfg.template, "custom");
}

#[test]
fn t133_config_with_vcpus() {
    let cfg = ChronoVmConfig::new("https://test.com", "key").with_vcpus(8);
    assert_eq!(cfg.vcpus, 8);
}

#[test]
fn t134_config_with_mem_mib() {
    let cfg = ChronoVmConfig::new("https://test.com", "key").with_mem_mib(4096);
    assert_eq!(cfg.mem_mib, 4096);
}

#[test]
fn t135_config_with_workdir() {
    let cfg = ChronoVmConfig::new("https://test.com", "key").with_workdir("/custom");
    assert_eq!(cfg.workdir, "/custom");
}

// ---------------------------------------------------------------------------
// Checkpoint extraction
// ---------------------------------------------------------------------------

#[test]
fn t140_extract_checkpoint_id_daemon() {
    let resp = serde_json::json!({
        "daemon": {
            "ckpt_id": "ckpt-123"
        }
    });
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, Some("ckpt-123".to_string()));
}

#[test]
fn t141_extract_checkpoint_id_top_level() {
    let resp = serde_json::json!({
        "checkpoint_id": "ckpt-456"
    });
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, Some("ckpt-456".to_string()));
}

#[test]
fn t142_extract_checkpoint_id_none() {
    let resp = serde_json::json!({});
    let id = extract_checkpoint_id(&resp);
    assert_eq!(id, None);
}

// ---------------------------------------------------------------------------
// ChronoVmSurrealWorker
// ---------------------------------------------------------------------------

#[test]
fn t150_worker_name() {
    let worker = ChronoVmSurrealWorker::from_api_key("test_key");
    assert!(worker.is_ok());
    let worker = worker.unwrap();
    assert_eq!(worker.worker_name(), "chronovm-surrealdb-worker");
}

#[test]
fn t151_worker_tracked_counts() {
    let worker = ChronoVmSurrealWorker::from_api_key("test_key").unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let ws_count = rt.block_on(worker.tracked_workspace_count());
    let snap_count = rt.block_on(worker.tracked_snapshot_count());
    assert_eq!(ws_count, 0);
    assert_eq!(snap_count, 0);
}

#[test]
fn t152_worker_get_workspace_unknown() {
    let worker = ChronoVmSurrealWorker::from_api_key("test_key").unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let result = rt.block_on(worker.get_workspace("unknown"));
    assert!(result.is_none());
}

#[test]
fn t153_worker_get_snapshot_unknown() {
    let worker = ChronoVmSurrealWorker::from_api_key("test_key").unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let result = rt.block_on(worker.get_snapshot("unknown"));
    assert!(result.is_none());
}