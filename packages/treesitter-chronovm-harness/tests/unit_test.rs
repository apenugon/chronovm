//! Comprehensive unit tests for the Tree-sitter ChronoVM harness crate.

use treesitter_chronovm_harness::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_treesitter_command, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, derive_cache_key, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, ChronoVmEngine, ChronoVmTreeSitterHarness,
    CreateSandboxRequest, Error, ErrorKind, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_TREE_SITTER_BIN,
    DEFAULT_TREE_SITTER_WORKDIR, DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX,
    MAX_FANOUT_WIDTH, TreeSitterAction, TreeSitterArtifactKind, TreeSitterEnvReason,
    TreeSitterFanoutReport, TreeSitterJobOutcome, TreeSitterJobSpec, TreeSitterKvmHarness,
    TreeSitterWorkspace, TreeSitterWorkspaceSnapshot, TreeSitterWorkspaceSpec, UNKNOWN_EXIT_CODE,
    WORKDIR_ENV,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__TREESITTER_CVM_EXIT__:");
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
fn t07_default_treesitter_workdir() {
    assert_eq!(DEFAULT_TREE_SITTER_WORKDIR, "/workspace");
    assert_eq!(DEFAULT_TREE_SITTER_BIN, "tree-sitter");
}

// ---------------------------------------------------------------------------
// shell quoting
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

#[test]
fn t17_shell_quote_backtick() {
    assert_eq!(shell_quote("`id`"), "'`id`'");
}

// ---------------------------------------------------------------------------
// env / cwd / timeout command composition
// ---------------------------------------------------------------------------

#[test]
fn t20_build_env_export_quotes_values() {
    assert_eq!(
        build_env_export("TREE_SITTER_FEATURE", "1"),
        "export 'TREE_SITTER_FEATURE'='1'"
    );
}

#[test]
fn t21_build_env_export_with_space() {
    assert_eq!(
        build_env_export("CFLAGS", "-g -O2"),
        "export 'CFLAGS'='-g -O2'"
    );
}

#[test]
fn t22_env_and_cwd_with_cwd() {
    let cmd = build_env_and_cwd_command("tree-sitter test", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && tree-sitter test");
}

#[test]
fn t23_env_and_cwd_without_cwd() {
    let cmd = build_env_and_cwd_command("tree-sitter test", None, &[]);
    assert_eq!(cmd, "tree-sitter test");
}

#[test]
fn t24_env_and_cwd_blank_cwd_ignored() {
    let cmd = build_env_and_cwd_command("tree-sitter test", Some("   "), &[]);
    assert_eq!(cmd, "tree-sitter test");
}

#[test]
fn t25_env_and_cwd_with_env_vars() {
    let cmd = build_env_and_cwd_command(
        "tree-sitter test",
        Some("/workspace"),
        &[("CI", "true"), ("RUST_BACKTRACE", "0")],
    );
    assert_eq!(
        cmd,
        "cd '/workspace' && export 'CI'='true' && export 'RUST_BACKTRACE'='0' && tree-sitter test"
    );
}

#[test]
fn t26_command_with_timeout() {
    let cmd = build_command_with_timeout("tree-sitter test", None, Some(60));
    assert_eq!(cmd, "timeout 60 sh -c 'tree-sitter test'");
}

#[test]
fn t27_command_with_timeout_and_cwd() {
    let cmd = build_command_with_timeout("tree-sitter test", Some("/workspace"), Some(5));
    assert_eq!(cmd, r#"timeout 5 sh -c 'cd '\''/workspace'\'' && tree-sitter test'"#);
}

#[test]
fn t28_command_without_timeout() {
    let cmd = build_command_with_timeout("tree-sitter test", None, None);
    assert_eq!(cmd, "tree-sitter test");
}

#[test]
fn t29_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("tree-sitter test", None, Some(0));
    assert_eq!(cmd, "tree-sitter test");
}

#[test]
fn t30_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("__rc=$?"));
    assert!(wrapped.contains("echo hi"));
}

#[test]
fn t31_mkdir_script() {
    assert_eq!(build_mkdir_script("/workspace"), "mkdir -p '/workspace'");
}

#[test]
fn t32_read_file_script() {
    assert_eq!(
        build_read_file_script("/workspace/src/parser.c"),
        "base64 '/workspace/src/parser.c'"
    );
}

#[test]
fn t33_write_file_script() {
    let script = build_write_file_script("/workspace/grammar.js", "QUJD");
    assert!(script.contains("base64 -d"));
    assert!(script.contains("QUJD"));
    assert!(script.contains("'/workspace/grammar.js'"));
    assert!(script.contains("mkdir -p"));
}

// ---------------------------------------------------------------------------
// exit-code sentinel extraction
// ---------------------------------------------------------------------------

#[test]
fn t40_extract_exit_code_success() {
    let (clean, code) = extract_exit_code("output line\n__TREESITTER_CVM_EXIT__:0\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains(EXIT_SENTINEL_PREFIX));
}

#[test]
fn t41_extract_exit_code_failure() {
    let (_, code) = extract_exit_code("__TREESITTER_CVM_EXIT__:101\n");
    assert_eq!(code, 101);
}

#[test]
fn t42_extract_exit_code_missing_sentinel() {
    let (clean, code) = extract_exit_code("no sentinel here\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "no sentinel here\n");
}

#[test]
fn t43_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "");
}

#[test]
fn t44_extract_exit_code_cmd_done_fallback() {
    let (_, code) = extract_exit_code("__CMD_DONE__:7\n");
    assert_eq!(code, 7);
}

#[test]
fn t45_extract_exit_code_primary_sentinel_wins() {
    let (_, code) = extract_exit_code("__TREESITTER_CVM_EXIT__:3\n__CMD_DONE__:9\n");
    assert_eq!(code, 3);
}

#[test]
fn t46_extract_exit_code_garbage_sentinel_ignored() {
    let (_, code) = extract_exit_code("__TREESITTER_CVM_EXIT__:abc\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
}

#[test]
fn t47_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(101));
}

// ---------------------------------------------------------------------------
// base64 helpers
// ---------------------------------------------------------------------------

#[test]
fn t50_encode_base64_roundtrip() {
    let bytes = b"tree-sitter";
    let enc = encode_base64(bytes);
    assert_eq!(enc, "dHJlZS1zaXR0ZXI=");
    assert_eq!(decode_base64_lenient(&enc).as_deref(), Some(&b"tree-sitter"[..]));
}

#[test]
fn t51_decode_base64_strips_whitespace() {
    let dec = decode_base64_lenient("ZGl\n veHVz\r\n");
    assert_eq!(dec.as_deref(), Some(&b"dioxus"[..]));
}

#[test]
fn t52_decode_base64_empty() {
    let dec = decode_base64_lenient("   ");
    assert_eq!(dec.as_deref(), Some(&[][..]));
}

#[test]
fn t53_decode_base64_invalid() {
    assert!(decode_base64_lenient("!!!!not base64!!!!").is_none());
}

#[test]
fn t54_encode_base64_empty_bytes() {
    assert_eq!(encode_base64(&[]), "");
}

#[test]
fn t55_encode_base64_grammar_source() {
    let enc = encode_base64(b"grammar.js");
    assert_eq!(enc, "Z3JhbW1hci5qcw==");
    assert_eq!(
        decode_base64_lenient(&enc).as_deref(),
        Some(&b"grammar.js"[..])
    );
}

// ---------------------------------------------------------------------------
// checkpoint id extraction
// ---------------------------------------------------------------------------

#[test]
fn t60_extract_checkpoint_id_daemon_nested() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "ckpt-1"}});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-1"));
}

#[test]
fn t61_extract_checkpoint_id_toplevel() {
    let v = serde_json::json!({"checkpoint_id": "ckpt-2"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-2"));
}

#[test]
fn t62_extract_checkpoint_id_generic_id() {
    let v = serde_json::json!({"id": "ckpt-3"});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-3"));
}

#[test]
fn t63_extract_checkpoint_id_missing() {
    let v = serde_json::json!({"nope": true});
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t64_extract_checkpoint_id_skips_blank() {
    let v = serde_json::json!({"daemon": {"ckpt_id": "", "checkpoint_id": "ckpt-4"}});
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("ckpt-4"));
}

// ---------------------------------------------------------------------------
// status mapping
// ---------------------------------------------------------------------------

fn status(code: u16) -> reqwest::StatusCode {
    reqwest::StatusCode::from_u16(code).unwrap_or_else(|_| unreachable!("valid status"))
}

#[test]
fn t70_status_401_denied() {
    let e = map_status_error(status(401), "no", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
}

#[test]
fn t71_status_404_unavailable() {
    let e = map_status_error(status(404), "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t72_status_409_invalid() {
    let e = map_status_error(status(409), "conflict", "exec");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn t73_status_429_unavailable() {
    let e = map_status_error(status(429), "slow", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t74_status_500_http() {
    let e = map_status_error(status(500), "boom", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// action enum
// ---------------------------------------------------------------------------

#[test]
fn t80_action_generate() {
    assert_eq!(TreeSitterAction::Generate.as_str(), "generate");
}

#[test]
fn t81_action_test() {
    assert_eq!(TreeSitterAction::Test.as_str(), "test");
}

#[test]
fn t82_action_parse() {
    assert_eq!(TreeSitterAction::Parse.as_str(), "parse");
}

#[test]
fn t83_action_highlight() {
    assert_eq!(TreeSitterAction::Highlight.as_str(), "highlight");
}

#[test]
fn t84_action_fuzz() {
    assert_eq!(TreeSitterAction::Fuzz.as_str(), "fuzz");
}

#[test]
fn t85_action_serde_roundtrip() {
    let json = serde_json::to_string(&TreeSitterAction::Highlight).unwrap_or_else(|_| unreachable!());
    assert_eq!(json, "\"highlight\"");
    let back: TreeSitterAction =
        serde_json::from_str("\"fuzz\"").unwrap_or_else(|_| unreachable!());
    assert_eq!(back, TreeSitterAction::Fuzz);
}

#[test]
fn t86_action_requires_generated_parser() {
    assert!(!TreeSitterAction::Generate.requires_generated_parser());
    assert!(TreeSitterAction::Test.requires_generated_parser());
    assert!(TreeSitterAction::Parse.requires_generated_parser());
    assert!(TreeSitterAction::Highlight.requires_generated_parser());
    assert!(TreeSitterAction::Fuzz.requires_generated_parser());
}

#[test]
fn t87_action_corpus_sweep_classification() {
    assert!(!TreeSitterAction::Generate.is_corpus_sweep());
    assert!(TreeSitterAction::Test.is_corpus_sweep());
    assert!(TreeSitterAction::Parse.is_corpus_sweep());
    assert!(TreeSitterAction::Highlight.is_corpus_sweep());
    assert!(TreeSitterAction::Fuzz.is_corpus_sweep());
}

// ---------------------------------------------------------------------------
// env reason enum
// ---------------------------------------------------------------------------

#[test]
fn t90_env_reason_as_str() {
    assert_eq!(
        TreeSitterEnvReason::ParallelCoWFanout.as_str(),
        "parallel_cow_fanout"
    );
    assert_eq!(
        TreeSitterEnvReason::NativeToolchainRequired.as_str(),
        "native_toolchain_required"
    );
    assert_eq!(
        TreeSitterEnvReason::UntrustedGrammars.as_str(),
        "untrusted_grammars"
    );
    assert_eq!(
        TreeSitterEnvReason::UntrustedFuzzing.as_str(),
        "untrusted_fuzzing"
    );
    assert_eq!(TreeSitterEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    assert_eq!(
        TreeSitterEnvReason::ExplicitPolicyOverride.as_str(),
        "explicit_policy_override"
    );
}

#[test]
fn t91_env_reason_serde_roundtrip() {
    let json = serde_json::to_string(&TreeSitterEnvReason::IdleCostFreeze)
        .unwrap_or_else(|_| unreachable!());
    assert_eq!(json, "\"idle_cost_freeze\"");
    let back: TreeSitterEnvReason =
        serde_json::from_str("\"untrusted_grammars\"").unwrap_or_else(|_| unreachable!());
    assert_eq!(back, TreeSitterEnvReason::UntrustedGrammars);
}

// ---------------------------------------------------------------------------
// artifact kind enum
// ---------------------------------------------------------------------------

#[test]
fn t100_artifact_kind_as_str() {
    assert_eq!(TreeSitterArtifactKind::GeneratedParser.as_str(), "generated_parser");
    assert_eq!(
        TreeSitterArtifactKind::GeneratedGrammarJson.as_str(),
        "generated_grammar_json"
    );
    assert_eq!(
        TreeSitterArtifactKind::GeneratedNodeTypes.as_str(),
        "generated_node_types"
    );
    assert_eq!(
        TreeSitterArtifactKind::CompiledParserSharedObject.as_str(),
        "compiled_parser_shared_object"
    );
    assert_eq!(TreeSitterArtifactKind::FuzzCorpus.as_str(), "fuzz_corpus");
    assert_eq!(TreeSitterArtifactKind::TreeDump.as_str(), "tree_dump");
}

#[test]
fn t101_artifact_kind_path_generated_parser() {
    let p = TreeSitterArtifactKind::GeneratedParser.artifact_path("/workspace");
    assert_eq!(p, "/workspace/src/parser.c");
}

#[test]
fn t102_artifact_kind_path_generated_json() {
    let p = TreeSitterArtifactKind::GeneratedGrammarJson.artifact_path("/workspace");
    assert_eq!(p, "/workspace/src/grammar.json");
}

#[test]
fn t103_artifact_kind_path_node_types() {
    let p = TreeSitterArtifactKind::GeneratedNodeTypes.artifact_path("/workspace");
    assert_eq!(p, "/workspace/src/node-types.json");
}

#[test]
fn t104_artifact_kind_path_compiled_so() {
    let p = TreeSitterArtifactKind::CompiledParserSharedObject.artifact_path("/workspace");
    assert_eq!(p, "/workspace/parser");
}

#[test]
fn t105_artifact_kind_path_fuzz_corpus() {
    let p = TreeSitterArtifactKind::FuzzCorpus.artifact_path("/workspace");
    assert_eq!(p, "/workspace/corpus");
}

#[test]
fn t106_artifact_kind_path_tree_dump() {
    let p = TreeSitterArtifactKind::TreeDump.artifact_path("/workspace");
    assert_eq!(p, "/workspace/tree.sx");
}

#[test]
fn t107_artifact_kind_path_strips_trailing_slash() {
    let p = TreeSitterArtifactKind::GeneratedParser.artifact_path("/workspace/");
    assert!(!p.contains("//"));
    assert!(p.ends_with("/src/parser.c"));
}

#[test]
fn t108_artifact_kind_serde_roundtrip() {
    let json = serde_json::to_string(&TreeSitterArtifactKind::FuzzCorpus)
        .unwrap_or_else(|_| unreachable!());
    assert_eq!(json, "\"fuzz_corpus\"");
}

// ---------------------------------------------------------------------------
// workspace spec
// ---------------------------------------------------------------------------

#[test]
fn t110_workspace_spec_defaults() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust");
    assert_eq!(spec.workspace_id, "ws-1");
    assert_eq!(spec.grammar_name, "tree-sitter-rust");
    assert_eq!(spec.template, DEFAULT_TEMPLATE);
    assert_eq!(spec.workdir, "/workspace");
    assert_eq!(spec.vcpus, DEFAULT_VCPUS);
    assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
    assert!(spec.env_vars.is_empty());
    assert!(spec.validate().is_ok());
}

#[test]
fn t111_workspace_spec_rejects_blank_id() {
    let spec = TreeSitterWorkspaceSpec::new("  ", "tree-sitter-rust");
    assert!(spec.validate().is_err());
}

#[test]
fn t112_workspace_spec_rejects_blank_grammar_name() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "   ");
    let e = spec.validate().err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[test]
fn t113_workspace_spec_rejects_relative_workdir() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust")
        .with_workdir("grammars/rust");
    assert!(spec.validate().is_err());
}

#[test]
fn t114_workspace_spec_rejects_blank_template() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust").with_template("   ");
    assert!(spec.validate().is_err());
}

#[test]
fn t115_workspace_spec_rejects_zero_vcpus() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust").with_sizing(0, 2048);
    assert!(spec.validate().is_err());
}

#[test]
fn t116_workspace_spec_sanitize_zero_mem() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust").with_sizing(2, 0);
    assert_eq!(spec.mem_mib, 1);
    assert!(spec.validate().is_ok());
}

#[test]
fn t117_workspace_spec_rejects_blank_env_key() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust").with_env(" ", "1");
    assert!(spec.validate().is_err());
}

#[test]
fn t118_workspace_spec_with_env_appends() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust")
        .with_env("A", "1")
        .with_env("B", "2");
    assert_eq!(spec.env_vars.len(), 2);
}

#[test]
fn t119_workspace_spec_at_helper_sets_workdir() {
    let spec = TreeSitterWorkspaceSpec::at("ws-1", "tree-sitter-json", "/workspace/grammars/json");
    assert_eq!(spec.workdir, "/workspace/grammars/json");
    assert_eq!(spec.grammar_name, "tree-sitter-json");
    assert!(spec.validate().is_ok());
}

#[test]
fn t120_workspace_spec_grammar_js_path() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust");
    assert_eq!(spec.grammar_js_path(), "/workspace/grammar.js");
}

#[test]
fn t121_workspace_spec_grammar_js_path_nested() {
    let spec = TreeSitterWorkspaceSpec::at("ws-1", "tree-sitter-rust", "/workspace/grammars/rust");
    assert_eq!(spec.grammar_js_path(), "/workspace/grammars/rust/grammar.js");
}

#[test]
fn t122_workspace_spec_tree_sitter_json_path() {
    let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust");
    assert_eq!(spec.tree_sitter_json_path(), "/workspace/tree-sitter.json");
}

// ---------------------------------------------------------------------------
// job spec + command rendering
// ---------------------------------------------------------------------------

#[test]
fn t130_job_spec_defaults() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test);
    assert_eq!(job.job_id, "j0");
    assert_eq!(job.action, TreeSitterAction::Test);
    assert_eq!(job.runner_cmd, DEFAULT_TREE_SITTER_BIN);
    assert!(job.filter.is_none());
    assert!(job.target_paths.is_empty());
    assert!(job.abi_version.is_none());
    assert!(!job.stat_only);
    assert!(job.cwd.is_none());
    assert!(job.env.is_empty());
    assert!(job.timeout_secs.is_none());
    assert!(job.validate().is_ok());
}

#[test]
fn t131_job_spec_rejects_blank_job_id() {
    let job = TreeSitterJobSpec::new(" ", TreeSitterAction::Test);
    assert!(job.validate().is_err());
}

#[test]
fn t132_job_spec_rejects_blank_runner() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_runner("   ");
    assert!(job.validate().is_err());
}

#[test]
fn t133_job_spec_rejects_blank_filter() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_filter("  ");
    assert!(job.validate().is_err());
}

#[test]
fn t134_job_spec_rejects_blank_target() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Parse).with_target("  ");
    assert!(job.validate().is_err());
}

#[test]
fn t135_job_spec_rejects_zero_abi() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_abi(0);
    assert!(job.validate().is_err());
}

#[test]
fn t136_job_spec_rejects_relative_cwd() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_cwd("grammars/rust");
    let e = job.validate().err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[test]
fn t137_job_spec_allows_blank_cwd() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_cwd("  ");
    assert!(job.validate().is_ok());
}

#[test]
fn t138_job_spec_rejects_blank_env_key() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_env("", "1");
    assert!(job.validate().is_err());
}

#[test]
fn t139_job_spec_rejects_zero_timeout() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_timeout(0);
    assert!(job.validate().is_err());
}

#[test]
fn t140_job_spec_with_env_appends() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test)
        .with_env("A", "1")
        .with_env("B", "2");
    assert_eq!(job.env.len(), 2);
}

#[test]
fn t141_job_spec_with_targets_replaces() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test)
        .with_target("/a")
        .with_targets(["/b", "/c"]);
    assert_eq!(job.target_paths, vec!["/b", "/c"]);
}

#[test]
fn t142_treesitter_command_generate_minimal() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Generate);
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(cmd, "'tree-sitter' generate");
}

#[test]
fn t143_treesitter_command_test_minimal() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test);
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(cmd, "'tree-sitter' test");
}

#[test]
fn t144_treesitter_command_parse_target_quoted() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Parse)
        .with_target("/workspace/example.py");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(cmd, "'tree-sitter' parse '/workspace/example.py'");
}

#[test]
fn t145_treesitter_command_highlight() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Highlight)
        .with_target("/workspace/example.py");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.starts_with("'tree-sitter' highlight "));
    assert!(cmd.contains("'/workspace/example.py'"));
}

#[test]
fn t146_treesitter_command_fuzz_with_corpus_dir() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Fuzz)
        .with_target("/workspace/test/corpus")
        .with_timeout(3600);
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.starts_with("'tree-sitter' fuzz "));
    assert!(cmd.contains("'/workspace/test/corpus'"));
}

#[test]
fn t147_treesitter_command_filter_quoted() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test)
        .with_filter("basic arithmetic expressions");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--filter 'basic arithmetic expressions'"));
}

#[test]
fn t148_treesitter_command_blank_filter_ignored() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_filter("   ");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--filter"));
}

#[test]
fn t149_treesitter_command_abi_flag() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Generate).with_abi(14);
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--abi 14"));
}

#[test]
fn t150_treesitter_command_no_abi_by_default() {
    let cmd = build_treesitter_command(&TreeSitterJobSpec::new("j0", TreeSitterAction::Test))
        .unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--abi"));
}

#[test]
fn t151_treesitter_command_stat_flag() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_stat_only(true);
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains("--stat"));
}

#[test]
fn t152_treesitter_command_no_stat_by_default() {
    let cmd = build_treesitter_command(&TreeSitterJobSpec::new("j0", TreeSitterAction::Test))
        .unwrap_or_else(|_| unreachable!());
    assert!(!cmd.contains("--stat"));
}

#[test]
fn t153_treesitter_command_multiple_targets_preserve_order() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Parse)
        .with_targets(["/a.rs", "/b.rs", "/c.rs"]);
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(
        cmd,
        "'tree-sitter' parse '/a.rs' '/b.rs' '/c.rs'"
    );
}

#[test]
fn t154_treesitter_command_blank_targets_skipped() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Parse)
        .with_target("/a.rs")
        .with_target("   ")
        .with_target("/b.rs");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(cmd, "'tree-sitter' parse '/a.rs' '/b.rs'");
}

#[test]
fn t155_treesitter_command_rejects_blank_runner() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_runner("   ");
    let e = build_treesitter_command(&job).err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[test]
fn t156_treesitter_command_rendered_command_delegates() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test).with_filter("x");
    let a = job.rendered_command().unwrap_or_else(|_| unreachable!());
    let b = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(a, b);
}

#[test]
fn t157_treesitter_command_custom_runner_quoted() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test)
        .with_runner("/usr/local/bin/tree-sitter");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.starts_with("'/usr/local/bin/tree-sitter' test"));
}

#[test]
fn t158_treesitter_command_path_with_space_quoted() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Parse)
        .with_runner("/opt/ts cli/tree-sitter")
        .with_target("/tmp/my file.rs");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(
        cmd,
        "'/opt/ts cli/tree-sitter' parse '/tmp/my file.rs'"
    );
}

#[test]
fn t159_treesitter_command_single_quote_in_target() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Parse).with_target("it's.rs");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert!(cmd.contains(r#"'it'\''s.rs'"#));
}

#[test]
fn t160_treesitter_command_flag_order() {
    let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test)
        .with_abi(14)
        .with_stat_only(true)
        .with_filter("f")
        .with_target("/t");
    let cmd = build_treesitter_command(&job).unwrap_or_else(|_| unreachable!());
    assert_eq!(cmd, "'tree-sitter' test --abi 14 --stat --filter 'f' '/t'");
}

// ---------------------------------------------------------------------------
// outcome + report
// ---------------------------------------------------------------------------

fn sample_outcome(job: &str, action: TreeSitterAction, code: i32) -> TreeSitterJobOutcome {
    TreeSitterJobOutcome {
        job_id: job.to_string(),
        action,
        workspace_id: "ws-1".to_string(),
        sandbox_id: "sbx-1".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 5,
    }
}

#[test]
fn t170_outcome_is_success() {
    assert!(sample_outcome("a", TreeSitterAction::Test, 0).is_success());
    assert!(!sample_outcome("a", TreeSitterAction::Test, 101).is_success());
}

#[test]
fn t171_outcome_serde_roundtrip() {
    let outcome = sample_outcome("a", TreeSitterAction::Fuzz, 0);
    let json = serde_json::to_string(&outcome).unwrap_or_else(|_| unreachable!());
    assert!(json.contains("\"fuzz\""));
    let back: TreeSitterJobOutcome =
        serde_json::from_str(&json).unwrap_or_else(|_| unreachable!());
    assert_eq!(back, outcome);
}

#[test]
fn t172_report_retally_mixed() {
    let mut report = TreeSitterFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![
            sample_outcome("a", TreeSitterAction::Test, 0),
            sample_outcome("b", TreeSitterAction::Test, 1),
            sample_outcome("c", TreeSitterAction::Fuzz, 0),
        ],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert_eq!(report.passed, 2);
    assert_eq!(report.failed, 1);
}

#[test]
fn t173_report_all_passed_true() {
    let report = TreeSitterFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome("a", TreeSitterAction::Test, 0)],
        passed: 1,
        failed: 0,
    };
    assert!(report.all_passed());
}

#[test]
fn t174_report_all_passed_false_when_empty() {
    let report = TreeSitterFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t175_report_all_passed_false_with_failure() {
    let mut report = TreeSitterFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![sample_outcome("a", TreeSitterAction::Test, 1)],
        passed: 0,
        failed: 0,
    };
    report.retally();
    assert!(!report.all_passed());
}

#[test]
fn t176_report_retally_empty_zeroed() {
    let mut report = TreeSitterFanoutReport {
        checkpoint_id: "ckpt-1".to_string(),
        outcomes: vec![],
        passed: 7,
        failed: 9,
    };
    report.retally();
    assert_eq!(report.passed, 0);
    assert_eq!(report.failed, 0);
}

// ---------------------------------------------------------------------------
// workspace + snapshot types
// ---------------------------------------------------------------------------

fn sample_workspace() -> TreeSitterWorkspace {
    TreeSitterWorkspace {
        workspace_id: "ws-1".to_string(),
        grammar_name: "tree-sitter-rust".to_string(),
        sandbox_id: "sbx-1".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("CI".to_string(), "true".to_string())],
        grammar_js_path: "/workspace/grammar.js".to_string(),
        tree_sitter_json_path: "/workspace/tree-sitter.json".to_string(),
        frozen: false,
    }
}

#[test]
fn t180_workspace_is_ready_when_not_frozen() {
    assert!(sample_workspace().is_ready());
}

#[test]
fn t181_workspace_not_ready_when_frozen() {
    let mut ws = sample_workspace();
    ws.frozen = true;
    assert!(!ws.is_ready());
}

#[test]
fn t182_workspace_env_pairs_borrowed() {
    let ws = sample_workspace();
    let pairs = ws.env_pairs();
    assert_eq!(pairs, vec![("CI", "true")]);
}

#[test]
fn t183_snapshot_new_and_validate() {
    let snap = TreeSitterWorkspaceSnapshot::new("ws-1", "ckpt-1", "treesitter:rust:ws-1:key");
    assert!(snap.validate().is_ok());
}

#[test]
fn t184_snapshot_validate_rejects_blank_workspace() {
    let snap = TreeSitterWorkspaceSnapshot::new(" ", "ckpt-1", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t185_snapshot_validate_rejects_blank_checkpoint() {
    let snap = TreeSitterWorkspaceSnapshot::new("ws-1", "", "key");
    assert!(snap.validate().is_err());
}

#[test]
fn t186_snapshot_validate_rejects_blank_cache_key() {
    let snap = TreeSitterWorkspaceSnapshot::new("ws-1", "ckpt-1", "  ");
    assert!(snap.validate().is_err());
}

#[test]
fn t187_snapshot_serde_roundtrip() {
    let snap = TreeSitterWorkspaceSnapshot::new("ws-1", "ckpt-1", "key");
    let json = serde_json::to_string(&snap).unwrap_or_else(|_| unreachable!());
    let back: TreeSitterWorkspaceSnapshot =
        serde_json::from_str(&json).unwrap_or_else(|_| unreachable!());
    assert_eq!(back, snap);
}

// ---------------------------------------------------------------------------
// config + client + engine constructors
// ---------------------------------------------------------------------------

#[test]
fn t190_config_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com/", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
}

#[test]
fn t191_config_defaults() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "k");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.workdir, DEFAULT_WORKDIR);
}

#[test]
fn t192_config_builder_overrides() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "k")
        .with_template("other")
        .with_vcpus(8)
        .with_mem_mib(4096)
        .with_workdir("/repo");
    assert_eq!(cfg.template, "other");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.workdir, "/repo");
}

#[test]
fn t193_config_missing_api_key() {
    std::env::remove_var(API_KEY_ENV);
    let e = ChronoVmConfig::from_env().err();
    assert!(matches!(e, Some(Error::MissingApiKey)));
}

#[test]
fn t194_client_construction() {
    let client = ChronoVmClient::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().template, DEFAULT_TEMPLATE);
}

#[test]
fn t195_client_url_helpers() {
    let client = ChronoVmClient::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(
        client.collection_url("edge/v1/sandboxes"),
        "https://chronovm.com/edge/v1/sandboxes"
    );
    assert_eq!(
        client.sandbox_subpath("sbx-1", "/sleep"),
        "https://chronovm.com/edge/v1/sandboxes/sbx-1/sleep"
    );
    assert_eq!(
        client.sandbox_subpath("sbx-1", "wake"),
        "https://chronovm.com/edge/v1/sandboxes/sbx-1/wake"
    );
}

#[test]
fn t196_engine_construction() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(engine.config().api_key, "k");
    assert_eq!(engine.config().template, "coding-agent");
}

#[tokio::test]
async fn t197_engine_clone_for_parallel_is_empty() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let clone = engine.clone_for_parallel();
    assert_eq!(clone.config().api_key, "k");
    assert_eq!(clone.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn t198_engine_resolve_unknown_passthrough() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(engine.resolve_sandbox_id("unknown").await, "unknown");
}

#[tokio::test]
async fn t199_engine_register_and_resolve() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    engine.register_sandbox("ws-1", "sbx-9".to_string()).await;
    assert_eq!(engine.resolve_sandbox_id("ws-1").await, "sbx-9");
    assert_eq!(engine.tracked_sandbox_count().await, 1);
    assert_eq!(engine.tracked_sandbox_names().await, vec!["ws-1".to_string()]);
    let taken = engine.unregister_take_sandbox("ws-1").await;
    assert_eq!(taken.as_deref(), Some("sbx-9"));
    assert_eq!(engine.tracked_sandbox_count().await, 0);
}

#[tokio::test]
async fn t200_engine_destroy_all_empty() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(engine.destroy_all_sandboxes().await.is_ok());
}

#[tokio::test]
async fn t201_engine_destroy_unknown_idempotent() {
    let engine = ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(engine.destroy_registered_sandbox("never-existed").await.is_ok());
}

#[tokio::test]
async fn t202_harness_requires_known_workspace() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = harness
        .run_job("nope", &TreeSitterJobSpec::new("j0", TreeSitterAction::Test))
        .await
        .err();
    assert!(matches!(e, Some(Error::State(_))));
}

#[tokio::test]
async fn t203_harness_rejects_blank_workspace_id() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = harness
        .run_job("  ", &TreeSitterJobSpec::new("j0", TreeSitterAction::Test))
        .await
        .err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t204_harness_run_job_validates_spec_before_state() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    // Blank job_id is rejected even though the workspace does not exist.
    let e = harness
        .run_job("ws-1", &TreeSitterJobSpec::new(" ", TreeSitterAction::Test))
        .await
        .err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t205_harness_snapshot_rejects_blank_cache_key() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = harness.snapshot_grammar_workspace("ws-1", " ").await.err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t206_harness_fanout_rejects_empty_jobs() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let snap = TreeSitterWorkspaceSnapshot::new("ws-1", "ckpt-1", "treesitter:rust:ws-1:k");
    let e = harness.fanout_corpus_cow("ws-1", &snap, &[]).await.err();
    assert!(matches!(e, Some(Error::Invalid(_))));
}

#[tokio::test]
async fn t207_harness_destroy_all_on_empty() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(harness.destroy_all().await.is_ok());
    assert_eq!(harness.tracked_workspace_count().await, 0);
    assert_eq!(harness.tracked_snapshot_count().await, 0);
}

#[test]
fn t208_harness_name_and_accessors() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert_eq!(
        TreeSitterKvmHarness::harness_name(&harness),
        "chronovm-treesitter-harness"
    );
    assert_eq!(harness.engine().config().template, "coding-agent");
    let arc = ChronoVmTreeSitterHarness::arc(
        ChronoVmEngine::from_api_key("k").unwrap_or_else(|_| unreachable!()),
    );
    assert_eq!(
        TreeSitterKvmHarness::harness_name(&*arc),
        "chronovm-treesitter-harness"
    );
}

#[tokio::test]
async fn t209_get_workspace_missing() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(harness.get_workspace("nope").await.is_none());
}

#[tokio::test]
async fn t210_get_snapshot_missing() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(harness.get_snapshot("nope").await.is_none());
}

#[tokio::test]
async fn t211_track_and_get_snapshot() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let snap = TreeSitterWorkspaceSnapshot::new("ws-1", "ckpt-1", "treesitter:rust:ws-1:key");
    harness.track_snapshot(&snap).await;
    assert_eq!(harness.tracked_snapshot_count().await, 1);
    let found = harness.get_snapshot("treesitter:rust:ws-1:key").await;
    assert!(found.is_some());
}

#[tokio::test]
async fn t212_freeze_unknown_workspace_state_error() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = harness.freeze_workspace("never-existed").await.err();
    assert!(matches!(e, Some(Error::State(_))));
}

#[tokio::test]
async fn t213_wake_unknown_workspace_state_error() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    let e = harness.wake_workspace("never-existed").await.err();
    assert!(matches!(e, Some(Error::State(_))));
}

#[tokio::test]
async fn t214_destroy_workspace_unknown_workspace() {
    let harness = ChronoVmTreeSitterHarness::from_api_key("k").unwrap_or_else(|_| unreachable!());
    assert!(harness.destroy_workspace("never-existed").await.is_ok());
}

// ---------------------------------------------------------------------------
// exec response normalization
// ---------------------------------------------------------------------------

fn exec_response(json: &str) -> ExecResponse {
    serde_json::from_str(json).unwrap_or_else(|e| panic!("bad json: {e}"))
}

#[test]
fn t220_exec_response_toplevel_stdout() {
    let resp = exec_response(r#"{"stdout":"hi","exit_code":0}"#);
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "hi\n");
    assert_eq!(out.exit_code, 0);
    assert!(out.is_success());
}

#[test]
fn t221_exec_response_daemon_clean_stdout_wins() {
    let resp = exec_response(
        r#"{"stdout":"top","daemon":{"clean_stdout":"clean","stdout":"dirty","stderr":"e","exit_code":0}}"#,
    );
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "clean\n");
    assert_eq!(out.stderr, "e");
}

#[test]
fn t222_exec_response_daemon_stdout_fallback() {
    let resp = exec_response(r#"{"daemon":{"stdout":"dirty"}}"#);
    assert_eq!(resp.into_outcome().stdout, "dirty\n");
}

#[test]
fn t223_exec_response_sentinel_drives_exit_code() {
    let resp = exec_response(r#"{"stdout":"ok\n__TREESITTER_CVM_EXIT__:42","exit_code":0}"#);
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 42);
}

#[test]
fn t224_exec_response_missing_fields_default() {
    let resp = exec_response("{}");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, UNKNOWN_EXIT_CODE);
    assert!(out.stdout.is_empty());
    assert!(out.stderr.is_empty());
}

#[test]
fn t225_create_request_serde_shape() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let json = serde_json::to_value(&req).unwrap_or_else(|_| unreachable!());
    assert_eq!(json["template"], "coding-agent");
    assert_eq!(json["vcpus"], 2);
    assert_eq!(json["mem_mib"], 2048);
}

// ---------------------------------------------------------------------------
// error taxonomy
// ---------------------------------------------------------------------------

#[test]
fn t230_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Failed.to_string(), "failed");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
    assert_eq!(ErrorKind::Buffer.to_string(), "buffer");
    assert_eq!(ErrorKind::Denied.to_string(), "denied");
    assert_eq!(ErrorKind::Unavailable.to_string(), "unavailable");
    assert_eq!(ErrorKind::Io.to_string(), "io");
}

#[test]
fn t231_error_variants_map_to_kinds() {
    assert_eq!(Error::Invalid("x".into()).kind(), ErrorKind::Invalid);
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
    assert_eq!(Error::MissingApiKey.kind(), ErrorKind::Invalid);
    assert_eq!(Error::HttpSetup("x".into()).kind(), ErrorKind::Invalid);
}

#[test]
fn t232_error_display_messages() {
    let e = Error::Invalid("bad".into());
    assert!(e.to_string().contains("bad"));
    let e = Error::Process("cmd".into());
    assert!(e.to_string().contains("cmd"));
    let e = Error::Http {
        operation: "exec",
        message: "boom".into(),
    };
    assert!(e.to_string().contains("exec"));
    assert!(e.to_string().contains("boom"));
    let e = Error::Decode {
        operation: "checkpoint",
        message: "bad shape".into(),
    };
    assert!(e.to_string().contains("checkpoint"));
}

#[test]
fn t233_missing_api_key_error_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("agent/trial"));
}

#[test]
fn t234_from_serde_json_error() {
    let e: Error = serde_json::from_str::<u8>("not a number")
        .err()
        .map_or(Error::MissingApiKey, Error::from);
    assert!(matches!(e, Error::Decode { .. }));
}

// ---------------------------------------------------------------------------
// derive_cache_key
// ---------------------------------------------------------------------------

#[test]
fn t240_derive_cache_key_deterministic() {
    let a = derive_cache_key(&[("grammar.js", b"grammar".as_slice())]);
    let b = derive_cache_key(&[("grammar.js", b"grammar".as_slice())]);
    assert_eq!(a, b);
    assert!(a.starts_with("fnv1a:"));
}

#[test]
fn t241_derive_cache_key_order_sensitive() {
    let a = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let b = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(a, b);
}

#[test]
fn t242_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}

#[test]
fn t243_derive_cache_key_scanner_change_detected() {
    let a = derive_cache_key(&[
        ("grammar.js", b"same".as_slice()),
        ("src/scanner.c", b"v1".as_slice()),
    ]);
    let b = derive_cache_key(&[
        ("grammar.js", b"same".as_slice()),
        ("src/scanner.c", b"v2".as_slice()),
    ]);
    assert_ne!(a, b);
}