//! `chronovm-aichat-tool` — CLI for sigoden/aichat's `llm-functions` contract.
//!
//! Supports two modes:
//!
//! 1. **Print declarations**: `chronovm-aichat-tool --print-declarations`
//!    outputs the `functions.json` array to stdout.
//!
//! 2. **Execute a tool**: `chronovm-aichat-tool <tool_name> '<json_args>'`
//!    executes the tool against ChronoVM Edge using `CHRONOVM_API_KEY`.
//!    If the `LLM_OUTPUT` env var is set (per aichat protocol), the result is
//!    written to that file; otherwise JSON is printed to stdout.

use std::process::ExitCode;

use aichat_chronovm_tool::{ChronoVmConfig, ChronoVmAiChatRunner, Error};
use serde_json::json;
use tracing::debug;

#[tokio::main]
async fn main() -> ExitCode {
    // Minimal tracing init (no subscriber needed for CLI output)

    let args: Vec<String> = std::env::args().collect();

    // --print-declarations mode
    if args.iter().any(|a| a == "--print-declarations") {
        println!("{}", serde_json::to_string_pretty(&ChronoVmAiChatRunner::declarations()).unwrap());
        return ExitCode::SUCCESS;
    }

    // Tool execution mode: <tool_name> <json_args>
    if args.len() < 3 {
        eprintln!("usage: chronovm-aichat-tool --print-declarations");
        eprintln!("       chronovm-aichat-tool <tool_name> '<json_args>'");
        return ExitCode::FAILURE;
    }

    let tool_name = &args[1];
    let json_args = &args[2];

    debug!("executing tool {tool_name}");

    // Build runner from environment
    let cfg = match ChronoVmConfig::from_env() {
        Ok(c) => c,
        Err(Error::MissingApiKey) => {
            eprintln!(
                "chronovm-aichat-tool: CHRONOVM_API_KEY not set \
                 (get a free key at https://chronovm.com/studio?tab=billing)"
            );
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("chronovm-aichat-tool: {e}");
            return ExitCode::FAILURE;
        }
    };

    let runner = ChronoVmAiChatRunner::new(std::sync::Arc::new(
        aichat_chronovm_tool::ChronoVmEngine::new(cfg).expect("client build failed"),
    ));

    // Execute the tool
    let result = match runner.execute_tool(tool_name, json_args).await {
        Ok(value) => value,
        Err(e) => {
            eprintln!("tool execution failed: {e}");
            return ExitCode::FAILURE;
        }
    };

    // Output according to aichat llm-functions protocol:
    // If LLM_OUTPUT env var is set, write JSON there; otherwise stdout.
    let output_path = std::env::var("LLM_OUTPUT").ok();
    let json_output = serde_json::to_string_pretty(&json!({ "result": result })).unwrap();

    if let Some(path) = output_path {
        if let Err(e) = std::fs::write(&path, &json_output) {
            eprintln!("failed to write to LLM_OUTPUT {path}: {e}");
            return ExitCode::FAILURE;
        }
        debug!("wrote result to LLM_OUTPUT {path}");
    } else {
        println!("{json_output}");
    }

    ExitCode::SUCCESS
}