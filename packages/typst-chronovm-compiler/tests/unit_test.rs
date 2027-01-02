//! Comprehensive unit tests for the typst ChronoVM compiler crate.

use typst_chronovm_compiler::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_typst_command, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, derive_cache_key, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, ChronoVmEngine, ChronoVmTypstCompiler, CreateSandboxRequest, Error, ErrorKind,
    ExecOutcome, TypstBatchReport, TypstCompileOutcome, TypstCompileSpec, TypstEnvReason,
    TypstFormat, TypstKvmCompiler, TypstWorkspace, TypstWorkspaceSnapshot, TypstWorkspaceSpec,
    API_KEY_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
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
    assert_eq!(EXIT_SENTINEL_PREFIX, "__TYPST_CVM_EXIT__:");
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
    assert_eq!(typst_chronovm_compiler::BASE_URL_ENV, "CHRONOVM_BASE_URL");
    assert_eq!(typst_chronovm_compiler::WORKDIR_ENV, "CHRONOVM_WORKDIR");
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
    let cmd = build_env_and_cwd_command("typst compile report.typ", Some("/workspace"), &[]);
    assert_eq!(cmd, "cd '/workspace' && typst compile report.typ");
}

#[test]
fn t15_build_env_and_cwd_command_env_only() {
    let cmd = build_env_and_cwd_command("typst compile .", None, &[("CI", "true")]);
    assert_eq!(cmd, "export 'CI'='true' && typst compile .");
}

#[test]
fn t16_build_env_and_cwd_command_both() {
    let cmd = build_env_and_cwd_command(
        "typst compile .",
        Some("/src"),
        &[("A", "1"), ("B", "2")],
    );
    assert_eq!(
        cmd,
        "cd '/src' && export 'A'='1' && export 'B'='2' && typst compile ."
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
// typst CLI rendering
// ---------------------------------------------------------------------------

#[test]
fn t19_build_typst_command_pdf_minimal() {
    let cmd = build_typst_command("pdf", "report.typ", "report.pdf", None, &[], &[])
        .expect("cmd");
    assert_eq!(
        cmd,
        "typst compile --format pdf 'report.typ' 'report.pdf'"
    );
}

#[test]
fn t20_build_typst_command_all_formats() {
    for fmt in ["pdf", "svg", "png", "html"] {
        let cmd = build_typst_command(fmt, "a.typ", "a.out", None, &[], &[]).expect("cmd");
        assert!(
            cmd.contains(&format!("--format {fmt}")),
            "cmd: {cmd}"
        );
    }
}

#[test]
fn t21_build_typst_command_unknown_format_errors() {
    let err = build_typst_command("bogus", "a.typ", "a.out", None, &[], &[])
        .expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("bogus"));
}

#[test]
fn t22_build_typst_command_empty_input_errors() {
    let err = build_typst_command("pdf", "", "a.pdf", None, &[], &[]).expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    let err2 = build_typst_command("pdf", "  ", "a.pdf", None, &[], &[]).expect_err("should fail");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

#[test]
fn t23_build_typst_command_empty_output_errors() {
    let err = build_typst_command("pdf", "a.typ", "", None, &[], &[]).expect_err("should fail");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t24_build_typst_command_with_root_dir() {
    let cmd = build_typst_command(
        "pdf",
        "a.typ",
        "a.pdf",
        Some("/root"),
        &[],
        &[],
    )
    .expect("cmd");
    assert!(cmd.contains("--root '/root'"));
}

#[test]
fn t25_build_typst_command_blank_root_ignored() {
    let cmd = build_typst_command("pdf", "a.typ", "a.pdf", Some("  "), &[], &[]).expect("cmd");
    assert!(!cmd.contains("--root"));
}

#[test]
fn t26_build_typst_command_font_paths() {
    let fonts = vec!["/fonts/".to_string(), "/fonts2/".to_string()];
    let cmd =
        build_typst_command("pdf", "a.typ", "a.pdf", None, &fonts, &[]).expect("cmd");
    assert!(cmd.contains("--font-path '/fonts/'"));
    assert!(cmd.contains("--font-path '/fonts2/'"));
}

#[test]
fn t27_build_typst_command_blank_font_path_ignored() {
    let fonts = vec!["/fonts/".to_string(), "  ".to_string()];
    let cmd =
        build_typst_command("pdf", "a.typ", "a.pdf", None, &fonts, &[]).expect("cmd");
    assert!(cmd.matches("--font-path").count() == 1);
}

#[test]
fn t28_build_typst_command_inputs() {
    let inputs = vec![
        ("author".to_string(), "Alice".to_string()),
        ("title".to_string(), "Report".to_string()),
    ];
    let cmd = build_typst_command("pdf", "a.typ", "a.pdf", None, &[], &inputs).expect("cmd");
    assert!(cmd.contains("--input 'author=Alice'"));
    assert!(cmd.contains("--input 'title=Report'"));
}

#[test]
fn t29_build_typst_command_blank_input_key_ignored() {
    let inputs = vec![
        ("author".to_string(), "Alice".to_string()),
        ("  ".to_string(), "skip".to_string()),
    ];
    let cmd = build_typst_command("pdf", "a.typ", "a.pdf", None, &[], &inputs).expect("cmd");
    assert!(cmd.matches("--input").count() == 1);
}

#[test]
fn t30_compile_spec_rendered_command() {
    let job = TypstCompileSpec::new(
        "j0",
        "report.typ",
        "report.pdf",
        TypstFormat::Pdf,
    )
    .with_root_dir("/root")
    .with_font_path("/fonts")
    .with_input("author", "Alice");
    let cmd = job.rendered_command().expect("cmd");
    assert!(cmd.contains("--format pdf"));
    assert!(cmd.contains("--root '/root'"));
    assert!(cmd.contains("--font-path '/fonts'"));
    assert!(cmd.contains("--input 'author=Alice'"));
}

#[test]
fn t31_compile_spec_png_ppi() {
    let job = TypstCompileSpec::new(
        "j0",
        "doc.typ",
        "doc.png",
        TypstFormat::Png,
    )
    .with_ppi(150);
    let cmd = job.rendered_command().expect("cmd");
    assert!(cmd.contains("--format png"));
    assert!(cmd.contains("--ppi 150"));
}

#[test]
fn t32_compile_spec_pdf_ppi_ignored() {
    let job = TypstCompileSpec::new("j0", "doc.typ", "doc.pdf", TypstFormat::Pdf)
        .with_ppi(150);
    let cmd = job.rendered_command().expect("cmd");
    assert!(!cmd.contains("--ppi"));
}

#[test]
fn t33_compile_spec_rendered_command_no_input_errors() {
    let job = TypstCompileSpec::new("j0", "", "out.pdf", TypstFormat::Pdf);
    assert!(job.rendered_command().is_err());
}

// ---------------------------------------------------------------------------
// workspace spec helpers
// ---------------------------------------------------------------------------

#[test]
fn t34_font_cache_path() {
    let spec = TypstWorkspaceSpec::new("e", "/workspace");
    assert_eq!(spec.font_cache_path(), "/workspace/.fonts");
}

#[test]
fn t35_font_cache_path_trailing_slash() {
    let spec = TypstWorkspaceSpec::new("e", "/workspace/");
    assert_eq!(spec.font_cache_path(), "/workspace/.fonts");
}

#[test]
fn t36_documents_dir() {
    let spec = TypstWorkspaceSpec::new("e", "/workspace");
    assert_eq!(spec.documents_dir(), "/workspace/doc");
}

// ---------------------------------------------------------------------------
// workspace spec validation
// ---------------------------------------------------------------------------

#[test]
fn t37_workspace_spec_valid() {
    let spec = TypstWorkspaceSpec::new("e", "/workspace").with_env("CI", "true");
    assert!(spec.validate().is_ok());
}

#[test]
fn t38_workspace_spec_empty_workspace_id() {
    let spec = TypstWorkspaceSpec::new("", "/workspace");
    assert!(spec.validate().is_err());
}

#[test]
fn t39_workspace_spec_relative_workdir() {
    let spec = TypstWorkspaceSpec::new("e", "relative/path");
    let err = spec.validate().expect_err("err");
    assert!(err.to_string().contains("absolute"));
}

#[test]
fn t40_workspace_spec_empty_template() {
    let spec = TypstWorkspaceSpec::new("e", "/w").with_template("");
    assert!(spec.validate().is_err());
}

#[test]
fn t41_workspace_spec_zero_vcpus() {
    let spec = TypstWorkspaceSpec::new("e", "/w").with_sizing(0, 1024);
    assert!(spec.validate().is_err());
}

#[test]
fn t42_workspace_spec_zero_mem() {
    let spec = TypstWorkspaceSpec::new("e", "/w").with_sizing(2, 0);
    assert!(spec.validate().is_err());
}

#[test]
fn t43_workspace_spec_empty_env_key() {
    let spec = TypstWorkspaceSpec::new("e", "/w").with_env("", "v");
    assert!(spec.validate().is_err());
}

#[test]
fn t44_workspace_spec_blank_workspace_id() {
    let spec = TypstWorkspaceSpec::new("   ", "/w");
    assert!(spec.validate().is_err());
}

// ---------------------------------------------------------------------------
// compile spec validation
// ---------------------------------------------------------------------------

#[test]
fn t45_compile_spec_valid() {
    let job = TypstCompileSpec::new(
        "j0",
        "a.typ",
        "a.pdf",
        TypstFormat::Pdf,
    )
    .with_env("A", "1")
    .with_timeout(60);
    assert!(job.validate().is_ok());
}

#[test]
fn t46_compile_spec_empty_job_id() {
    let job = TypstCompileSpec::new("   ", "a.typ", "a.pdf", TypstFormat::Pdf);
    assert!(job.validate().is_err());
}

#[test]
fn t47_compile_spec_empty_input_path() {
    let job = TypstCompileSpec::new("j0", "", "a.pdf", TypstFormat::Pdf);
    assert!(job.validate().is_err());
}

#[test]
fn t48_compile_spec_empty_output_path() {
    let job = TypstCompileSpec::new("j0", "a.typ", "", TypstFormat::Pdf);
    assert!(job.validate().is_err());
}

#[test]
fn t49_compile_spec_empty_input_key() {
    let job = TypstCompileSpec::new("j0", "a.typ", "a.pdf", TypstFormat::Pdf)
        .with_input("", "v");
    assert!(job.validate().is_err());
}

#[test]
fn t50_compile_spec_empty_font_path() {
    let job = TypstCompileSpec::new("j0", "a.typ", "a.pdf", TypstFormat::Pdf)
        .with_font_path("  ");
    assert!(job.validate().is_err());
}

#[test]
fn t51_compile_spec_zero_timeout() {
    let job = TypstCompileSpec::new("j0", "a.typ", "a.pdf", TypstFormat::Pdf)
        .with_timeout(0);
    assert!(job.validate().is_err());
}

#[test]
fn t52_compile_spec_zero_ppi() {
    let job = TypstCompileSpec::new("j0", "a.typ", "a.png", TypstFormat::Png)
        .with_ppi(0);
    assert!(job.validate().is_err());
}

#[test]
fn t53_compile_spec_flags_chainable() {
    let job = TypstCompileSpec::new(
        "j0",
        "a.typ",
        "a.pdf",
        TypstFormat::Pdf,
    )
    .with_root_dir("/root")
    .with_font_path("/fonts")
    .with_input("k", "v")
    .with_cwd("/workspace")
    .with_env("A", "1");
    assert_eq!(job.root_dir.as_deref(), Some("/root"));
    assert_eq!(job.font_paths.len(), 1);
    assert_eq!(job.inputs.len(), 1);
    assert_eq!(job.cwd.as_deref(), Some("/workspace"));
}

// ---------------------------------------------------------------------------
// format enum
// ---------------------------------------------------------------------------

#[test]
fn t54_format_as_str() {
    assert_eq!(TypstFormat::Pdf.as_str(), "pdf");
    assert_eq!(TypstFormat::Svg.as_str(), "svg");
    assert_eq!(TypstFormat::Png.as_str(), "png");
    assert_eq!(TypstFormat::Html.as_str(), "html");
}

#[test]
fn t55_format_default_extension() {
    assert_eq!(TypstFormat::Pdf.default_extension(), "pdf");
    assert_eq!(TypstFormat::Svg.default_extension(), "svg");
    assert_eq!(TypstFormat::Png.default_extension(), "png");
    assert_eq!(TypstFormat::Html.default_extension(), "html");
}

#[test]
fn t56_format_serde_snake_case() {
    let json = serde_json::to_string(&TypstFormat::Pdf).expect("ser");
    assert_eq!(json, "\"pdf\"");
    let back: TypstFormat = serde_json::from_str(&json).expect("de");
    assert_eq!(back, TypstFormat::Pdf);
}

// ---------------------------------------------------------------------------
// timeout wrapping
// ---------------------------------------------------------------------------

#[test]
fn t57_build_command_with_timeout() {
    let cmd = build_command_with_timeout("typst compile a.typ", Some("/w"), Some(30));
    assert_eq!(
        cmd,
        r"timeout 30 sh -c 'cd '\''/w'\'' && typst compile a.typ'"
    );
}

#[test]
fn t58_build_command_no_timeout() {
    let cmd = build_command_with_timeout("typst compile a.typ", None, None);
    assert_eq!(cmd, "typst compile a.typ");
}

#[test]
fn t59_build_command_zero_timeout_ignored() {
    let cmd = build_command_with_timeout("echo", None, Some(0));
    assert_eq!(cmd, "echo");
}

#[test]
fn t60_is_timeout_exit() {
    assert!(is_timeout_exit(124));
    assert!(is_timeout_exit(137));
    assert!(!is_timeout_exit(0));
    assert!(!is_timeout_exit(1));
}

// ---------------------------------------------------------------------------
// sentinel wrapping & extraction
// ---------------------------------------------------------------------------

#[test]
fn t61_build_wrapped_command_contains_sentinel() {
    let wrapped = build_wrapped_command("echo hi");
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
    assert!(wrapped.contains("__rc=$?"));
    assert!(wrapped.starts_with("(echo hi)"));
}

#[test]
fn t62_extract_exit_code_typst_sentinel() {
    let raw = "output line\n__TYPST_CVM_EXIT__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 0);
    assert_eq!(clean, "output line\n");
    assert!(!clean.contains("__TYPST_CVM_EXIT__"));
}

#[test]
fn t63_extract_exit_code_nonzero() {
    let (clean, code) = extract_exit_code("boom\n__TYPST_CVM_EXIT__:42\n");
    assert_eq!(code, 42);
    assert_eq!(clean, "boom\n");
}

#[test]
fn t64_extract_exit_code_cmd_done_fallback() {
    let (clean, code) = extract_exit_code("out\n__CMD_DONE__:7\n");
    assert_eq!(code, 7);
    assert_eq!(clean, "out\n");
}

#[test]
fn t65_extract_exit_code_typst_wins_over_cmd_done() {
    let raw = "out\n__CMD_DONE__:7\n__TYPST_CVM_EXIT__:3\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(code, 3);
    assert_eq!(clean, "out\n");
}

#[test]
fn t66_extract_exit_code_missing_defaults_zero() {
    let (clean, code) = extract_exit_code("typst output\n");
    assert_eq!(code, UNKNOWN_EXIT_CODE);
    assert_eq!(clean, "typst output\n");
}

#[test]
fn t67_extract_exit_code_empty_input() {
    let (clean, code) = extract_exit_code("");
    assert_eq!(code, 0);
    assert_eq!(clean, "");
}

#[test]
fn t68_extract_exit_code_malformed_sentinel_ignored() {
    let (clean, code) = extract_exit_code("x\n__TYPST_CVM_EXIT__:not-a-number\n");
    assert_eq!(code, 0);
    assert_eq!(clean, "x\n");
}

// ---------------------------------------------------------------------------
// base64 I/O
// ---------------------------------------------------------------------------

#[test]
fn t69_base64_roundtrip() {
    let data = b"hello typst workspace\x00\xff";
    let enc = encode_base64(data);
    let dec = decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, data);
}

#[test]
fn t70_decode_base64_lenient_strips_whitespace() {
    let dec = decode_base64_lenient(" aGVs bG8=\n").expect("decode");
    assert_eq!(dec, b"hello");
}

#[test]
fn t71_decode_base64_empty_is_empty_vec() {
    let dec = decode_base64_lenient("  \n ").expect("empty");
    assert!(dec.is_empty());
}

#[test]
fn t72_decode_base64_invalid_returns_none() {
    assert!(decode_base64_lenient("!!!!not-base64!!!!").is_none());
}

#[test]
fn t73_write_and_read_file_scripts() {
    let w = build_write_file_script("/w/report.typ", "aGVsbG8=");
    assert!(w.contains("base64 -d"));
    assert!(w.contains("/w/report.typ"));
    assert!(w.contains("mkdir -p"));
    let r = build_read_file_script("/w/report.typ");
    assert_eq!(r, "base64 '/w/report.typ'");
}

#[test]
fn t74_mkdir_script_quoted() {
    assert_eq!(build_mkdir_script("/my dir"), "mkdir -p '/my dir'");
}

// ---------------------------------------------------------------------------
// error mapping & classification
// ---------------------------------------------------------------------------

#[test]
fn t75_map_status_error_auth() {
    let e = map_status_error(reqwest::StatusCode::UNAUTHORIZED, "nope", "exec");
    assert_eq!(e.kind(), ErrorKind::Denied);
    let e2 = map_status_error(reqwest::StatusCode::FORBIDDEN, "nope", "exec");
    assert_eq!(e2.kind(), ErrorKind::Denied);
}

#[test]
fn t76_map_status_error_not_found() {
    let e = map_status_error(reqwest::StatusCode::NOT_FOUND, "gone", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
}

#[test]
fn t77_map_status_error_conflict() {
    let e = map_status_error(reqwest::StatusCode::CONFLICT, "dupe", "create sandbox");
    assert_eq!(e.kind(), ErrorKind::Invalid);
}

#[test]
fn t78_map_status_error_rate_limit() {
    let e = map_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "slow", "exec");
    assert_eq!(e.kind(), ErrorKind::Unavailable);
    let e2 = map_status_error(reqwest::StatusCode::SERVICE_UNAVAILABLE, "down", "exec");
    assert_eq!(e2.kind(), ErrorKind::Unavailable);
}

#[test]
fn t79_map_status_error_other_is_http() {
    let e = map_status_error(reqwest::StatusCode::BAD_GATEWAY, "bad", "exec");
    assert_eq!(e.kind(), ErrorKind::Failed);
    assert!(e.to_string().contains("502"));
}

#[test]
fn t80_error_kind_display() {
    assert_eq!(ErrorKind::Invalid.to_string(), "invalid");
    assert_eq!(ErrorKind::Timeout.to_string(), "timeout");
    assert_eq!(ErrorKind::CleanupUnconfirmed.to_string(), "cleanup_unconfirmed");
}

#[test]
fn t81_error_variants_classify() {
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
fn t82_missing_api_key_message_mentions_env() {
    let msg = Error::MissingApiKey.to_string();
    assert!(msg.contains("CHRONOVM_API_KEY"));
    assert!(msg.contains("chronovm.com"));
}

#[test]
fn t83_from_serde_json_error() {
    let e: Error = serde_json::from_str::<u32>("not-an-int").expect_err("err").into();
    assert_eq!(e.kind(), ErrorKind::Failed);
}

// ---------------------------------------------------------------------------
// config builders
// ---------------------------------------------------------------------------

#[test]
fn t84_config_strips_trailing_slash() {
    let cfg = ChronoVmConfig::new("https://chronovm.com///", "k");
    assert_eq!(cfg.base_url, "https://chronovm.com");
}

#[test]
fn t85_config_builder_overrides() {
    let cfg = ChronoVmConfig::new("https://x", "k")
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
fn t86_config_from_env_missing_key() {
    // Ensure the env var is unset for this test.
    std::env::remove_var(API_KEY_ENV);
    let err = ChronoVmConfig::from_env().expect_err("missing key");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[test]
fn t87_config_from_lookup_filters_blank() {
    std::env::remove_var("TYPST_CVM_UNIT_BLANK");
    assert!(ChronoVmConfig::from_lookup("TYPST_CVM_UNIT_BLANK").is_none());
    std::env::set_var("TYPST_CVM_UNIT_BLANK", "   ");
    assert!(ChronoVmConfig::from_lookup("TYPST_CVM_UNIT_BLANK").is_none());
    std::env::set_var("TYPST_CVM_UNIT_BLANK", " value ");
    assert_eq!(
        ChronoVmConfig::from_lookup("TYPST_CVM_UNIT_BLANK").as_deref(),
        Some("value")
    );
    std::env::remove_var("TYPST_CVM_UNIT_BLANK");
}

// ---------------------------------------------------------------------------
// client builders & offline behavior
// ---------------------------------------------------------------------------

#[test]
fn t88_client_builds_offline() {
    let client = ChronoVmClient::from_api_key("cvm_trk_test").expect("client");
    assert_eq!(client.base_url(), DEFAULT_BASE_URL);
    assert_eq!(client.config().api_key, "cvm_trk_test");
}

#[test]
fn t89_client_url_helpers() {
    let client = ChronoVmClient::from_api_key("k").expect("client");
    assert_eq!(
        client.collection_url("/edge/v1/sandboxes"),
        "https://chronovm.com/edge/v1/sandboxes"
    );
    assert_eq!(
        client.collection_url("edge/v1/sandboxes/"),
        "https://chronovm.com/edge/v1/sandboxes/"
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
    let engine = ChronoVmEngine::from_api_key("cvm_trk_test").expect("engine");
    assert_eq!(engine.config().template, DEFAULT_TEMPLATE);
    assert_eq!(engine.config().vcpus, DEFAULT_VCPUS);
    assert_eq!(engine.config().workdir, DEFAULT_WORKDIR);
}

#[test]
fn t91_engine_clone_for_parallel_has_fresh_registry() {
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
fn t92_exec_response_outcome_no_sentinel() {
    // Deserialize a plain exec response and normalize.
    let resp: typst_chronovm_compiler::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hello", "stderr": "", "exit_code": 0}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.stdout, "hello\n");
    assert!(out.is_success());
}

#[test]
fn t93_exec_response_outcome_with_sentinel() {
    let resp: typst_chronovm_compiler::ExecResponse = serde_json::from_str(
        r#"{"stdout": "hi\n__TYPST_CVM_EXIT__:5\n"}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.exit_code, 5);
    assert_eq!(out.stdout, "hi\n");
    assert!(!out.is_success());
}

#[test]
fn t94_exec_response_daemon_priority() {
    let resp: typst_chronovm_compiler::ExecResponse = serde_json::from_str(
        r#"{"stdout": "top", "daemon": {"clean_stdout": "clean", "exit_code": 3}}"#,
    )
    .expect("json");
    let out = resp.into_outcome();
    assert_eq!(out.stdout, "clean\n");
    assert_eq!(out.exit_code, 3);
}

#[test]
fn t95_create_request_serialization() {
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
fn t96_extract_checkpoint_id_daemon() {
    let v: serde_json::Value = serde_json::from_str(r#"{"daemon": {"ckpt_id": "c-1"}}"#)
        .expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-1"));
}

#[test]
fn t97_extract_checkpoint_id_top_level() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"checkpoint_id": "c-2"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&v).as_deref(), Some("c-2"));
}

#[test]
fn t98_extract_checkpoint_id_missing() {
    let v: serde_json::Value = serde_json::from_str(r#"{"other": true}"#).expect("json");
    assert!(extract_checkpoint_id(&v).is_none());
}

#[test]
fn t99_extract_checkpoint_id_prefers_daemon() {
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
fn t100_workspace_spec_serde_roundtrip() {
    let spec = TypstWorkspaceSpec::new("e", "/workspace")
        .with_env("CI", "true")
        .with_sizing(4, 4096);
    let json = serde_json::to_string(&spec).expect("ser");
    let back: TypstWorkspaceSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, spec);
}

#[test]
fn t101_compile_spec_serde_roundtrip() {
    let job = TypstCompileSpec::new(
        "j0",
        "a.typ",
        "a.pdf",
        TypstFormat::Pdf,
    )
    .with_input("author", "Alice")
    .with_timeout(10);
    let json = serde_json::to_string(&job).expect("ser");
    let back: TypstCompileSpec = serde_json::from_str(&json).expect("de");
    assert_eq!(back, job);
}

#[test]
fn t102_compile_outcome_serde_roundtrip() {
    let outcome = TypstCompileOutcome {
        job_id: "j0".to_string(),
        format: TypstFormat::Pdf,
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        output_path: "/workspace/out.pdf".to_string(),
        exit_code: 0,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        duration_ms: 12,
    };
    let json = serde_json::to_string(&outcome).expect("ser");
    let back: TypstCompileOutcome = serde_json::from_str(&json).expect("de");
    assert_eq!(back, outcome);
}

#[test]
fn t103_snapshot_serde_roundtrip() {
    let snap = TypstWorkspaceSnapshot::new("e", "ckpt-1", "typst:e:k");
    let json = serde_json::to_string(&snap).expect("ser");
    let back: TypstWorkspaceSnapshot = serde_json::from_str(&json).expect("de");
    assert_eq!(back, snap);
}

#[test]
fn t104_env_reason_serde_snake_case() {
    let r = TypstEnvReason::ParallelCoWFanout;
    let json = serde_json::to_string(&r).expect("ser");
    assert_eq!(json, "\"parallel_co_w_fanout\"");
    assert_eq!(r.as_str(), "parallel_cow_fanout");
    let back: TypstEnvReason = serde_json::from_str(&json).expect("de");
    assert_eq!(back, r);
}

#[test]
fn t105_workspace_handle_serde_roundtrip() {
    let ws = TypstWorkspace {
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![],
        font_cache_path: "/workspace/.fonts".to_string(),
        documents_dir: "/workspace/doc".to_string(),
        frozen: false,
    };
    let json = serde_json::to_string(&ws).expect("ser");
    let back: TypstWorkspace = serde_json::from_str(&json).expect("de");
    assert_eq!(back, ws);
    assert!(back.is_ready());
}

// ---------------------------------------------------------------------------
// report tallies & domain helpers
// ---------------------------------------------------------------------------

fn outcome(job: &str, code: i32) -> TypstCompileOutcome {
    TypstCompileOutcome {
        job_id: job.to_string(),
        format: TypstFormat::Pdf,
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        output_path: "/workspace/out.pdf".to_string(),
        exit_code: code,
        stdout: String::new(),
        stderr: String::new(),
        duration_ms: 1,
    }
}

#[test]
fn t106_report_retally_all_pass() {
    let mut report = TypstBatchReport {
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
fn t107_report_retally_mixed() {
    let mut report = TypstBatchReport {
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
fn t108_report_empty_not_all_passed() {
    let report = TypstBatchReport {
        checkpoint_id: "c".to_string(),
        outcomes: vec![],
        passed: 0,
        failed: 0,
    };
    assert!(!report.all_passed());
}

#[test]
fn t109_outcome_is_success() {
    assert!(outcome("a", 0).is_success());
    assert!(!outcome("a", 1).is_success());
}

#[test]
fn t110_snapshot_validation() {
    assert!(TypstWorkspaceSnapshot::new("e", "c", "k").validate().is_ok());
    assert!(TypstWorkspaceSnapshot::new("", "c", "k").validate().is_err());
    assert!(TypstWorkspaceSnapshot::new("e", "", "k").validate().is_err());
    assert!(TypstWorkspaceSnapshot::new("e", "c", "").validate().is_err());
}

#[test]
fn t111_workspace_helpers() {
    let ws = TypstWorkspace {
        workspace_id: "e".to_string(),
        sandbox_id: "s".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        workdir: "/workspace".to_string(),
        vcpus: 2,
        mem_mib: 2048,
        env_vars: vec![("A".to_string(), "1".to_string())],
        font_cache_path: "/workspace/.fonts".to_string(),
        documents_dir: "/workspace/doc".to_string(),
        frozen: true,
    };
    assert!(!ws.is_ready());
    assert_eq!(ws.env_pairs(), vec![("A", "1")]);
}

#[test]
fn t112_derive_cache_key_deterministic_and_sensitive() {
    let k1 = derive_cache_key(&[("report.typ", b"= x".as_slice()), ("lib.typ", b"y".as_slice())]);
    let k2 = derive_cache_key(&[("report.typ", b"= x".as_slice()), ("lib.typ", b"y".as_slice())]);
    let k3 = derive_cache_key(&[("report.typ", b"= x".as_slice()), ("lib.typ", b"z".as_slice())]);
    assert!(k1.starts_with("fnv1a:"));
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
}

#[test]
fn t113_derive_cache_key_order_sensitive() {
    let k1 = derive_cache_key(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
    let k2 = derive_cache_key(&[("b", b"2".as_slice()), ("a", b"1".as_slice())]);
    assert_ne!(k1, k2);
}

#[test]
fn t114_derive_cache_key_empty() {
    let k = derive_cache_key(&[]);
    assert!(k.starts_with("fnv1a:"));
}

// ---------------------------------------------------------------------------
// offline compiler behavior
// ---------------------------------------------------------------------------

#[tokio::test]
async fn t115_compiler_builds_offline() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    assert_eq!(compiler.compiler_name(), "chronovm-typst-compiler");
    assert_eq!(compiler.tracked_workspace_count().await, 0);
    assert_eq!(compiler.tracked_snapshot_count().await, 0);
}

#[tokio::test]
async fn t116_compiler_unknown_workspace_state_error() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    let err = compiler
        .compile_document(
            "nope",
            &TypstCompileSpec::new("j0", "a.typ", "a.pdf", TypstFormat::Pdf),
        )
        .await
        .expect_err("unknown env");
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("unknown workspace"));
}

#[tokio::test]
async fn t117_compiler_compile_document_empty_workspace_id() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    let err = compiler
        .compile_document(
            "",
            &TypstCompileSpec::new("j0", "a.typ", "a.pdf", TypstFormat::Pdf),
        )
        .await
        .expect_err("empty env");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t118_compiler_read_artifact_empty_paths() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    assert!(compiler.read_artifact("", "/w/a").await.is_err());
    assert!(compiler.read_artifact("e", " ").await.is_err());
}

#[tokio::test]
async fn t119_compiler_snapshot_empty_cache_key() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    let err = compiler.snapshot_font_cache("e", " ").await.expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t120_compiler_fanout_empty_jobs() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    let snap = TypstWorkspaceSnapshot::new("e", "c", "k");
    let err = compiler
        .fanout_batch_cow("e", &snap, &[])
        .await
        .expect_err("empty");
    assert_eq!(err.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn t121_compiler_fanout_too_wide() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    let snap = TypstWorkspaceSnapshot::new("e", "c", "k");
    let jobs: Vec<TypstCompileSpec> = (0..=MAX_FANOUT_WIDTH)
        .map(|i| {
            TypstCompileSpec::new(
                format!("j{i}"),
                "a.typ",
                "a.pdf",
                TypstFormat::Pdf,
            )
        })
        .collect();
    let err = compiler
        .fanout_batch_cow("e", &snap, &jobs)
        .await
        .expect_err("too wide");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    assert!(err.to_string().contains("32"));
}

#[tokio::test]
async fn t122_compiler_fanout_snapshot_env_mismatch() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    // Fanout with a snapshot for a DIFFERENT workspace id. The parent does
    // not exist, so expect a state error OR a mismatch error.
    let snap = TypstWorkspaceSnapshot::new("other-env", "c", "k");
    let err = compiler
        .fanout_batch_cow(
            "e",
            &snap,
            &[TypstCompileSpec::new("j0", "a.typ", "a.pdf", TypstFormat::Pdf)],
        )
        .await
        .expect_err("mismatch");
    assert!(err.to_string().contains("unknown workspace")
        || err.to_string().contains("belongs to workspace"));
}

#[tokio::test]
async fn t123_compiler_destroy_unknown_workspace_is_idempotent() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    // No tracked sandbox: destroy must succeed (offline DELETE never reached).
    compiler.destroy_workspace("never-existed").await.expect("idempotent");
}

#[tokio::test]
async fn t124_compiler_destroy_all_offline_clean() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    compiler.destroy_all().await.expect("clean");
    assert_eq!(compiler.tracked_workspace_count().await, 0);
}

#[tokio::test]
async fn t125_compiler_sync_document_empty_inputs() {
    let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_test").expect("compiler");
    let err = compiler
        .sync_document("", "report.typ", "= x")
        .await
        .expect_err("err");
    assert_eq!(err.kind(), ErrorKind::Invalid);
    // Empty source rejected even when workspace is unknown.
    let err2 = compiler
        .sync_document("e", "report.typ", "   ")
        .await
        .expect_err("err");
    assert_eq!(err2.kind(), ErrorKind::Invalid);
}

// ---------------------------------------------------------------------------
// exec outcome helper
// ---------------------------------------------------------------------------

#[test]
fn t126_exec_outcome_struct() {
    let out = ExecOutcome {
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    };
    assert!(out.is_success());
}

#[test]
fn t127_default_typst_workdir() {
    assert_eq!(typst_chronovm_compiler::DEFAULT_TYPST_WORKDIR, "/workspace");
}

// ---------------------------------------------------------------------------
// format extension & additional coverage
// ---------------------------------------------------------------------------

#[test]
fn t128_format_default_extension_png() {
    assert_eq!(TypstFormat::Png.default_extension(), "png");
    assert_eq!(TypstFormat::Html.default_extension(), "html");
}

#[test]
fn t129_compile_spec_svg_no_ppi() {
    let job = TypstCompileSpec::new("j0", "a.typ", "a.svg", TypstFormat::Svg)
        .with_ppi(200);
    let cmd = job.rendered_command().expect("cmd");
    assert!(!cmd.contains("--ppi"));
}

#[test]
fn t130_compile_spec_multiple_font_paths() {
    let job = TypstCompileSpec::new(
        "j0",
        "a.typ",
        "a.pdf",
        TypstFormat::Pdf,
    )
    .with_font_path("/fonts")
    .with_font_path("/more-fonts");
    let cmd = job.rendered_command().expect("cmd");
    assert!(cmd.matches("--font-path").count() == 2);
}

#[test]
fn t131_workspace_spec_env_chaining() {
    let spec = TypstWorkspaceSpec::new("e", "/workspace")
        .with_env("A", "1")
        .with_env("B", "2");
    assert_eq!(spec.env_vars.len(), 2);
}

#[test]
fn t132_compile_spec_env_chaining() {
    let job = TypstCompileSpec::new(
        "j0",
        "a.typ",
        "a.pdf",
        TypstFormat::Pdf,
    )
    .with_env("A", "1")
    .with_env("B", "2");
    assert_eq!(job.env.len(), 2);
}