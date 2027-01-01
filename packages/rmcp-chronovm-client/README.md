# `rmcp-chronovm-client`

Pure-Rust (`#![forbid(unsafe_code)]`, `rustls-tls`, zero OpenSSL) Streamable HTTP MCP client & zero-auth trial sandbox toolkit for [`modelcontextprotocol/rust-sdk`](https://github.com/modelcontextprotocol/rust-sdk) (`rmcp`) developers connecting Rust agents to [ChronoVM](https://chronovm.com)'s live MCP server at `https://chronovm.com/mcp` (`16` tools · `7` prompts · `39` resources).

## Features
- Speaks MCP Streamable HTTP (`2025-06-18`) cleanly: `initialize`, `MCP-Session-Id` tracking, `notifications/initialized`, `tools/list`, `tools/call`, `resources/list`, `prompts/list`, and `DELETE /mcp` teardown.
- Decodes both `application/json` and `text/event-stream` SSE (`data: {...}`) JSON-RPC responses.
- **Zero-auth discovery & instant trial:** call `mint_agent_trial_key()` (no API key or browser needed — returns a live 24h `$0.25` `cvm_trk_*` key) or `playground_swarm_merge()` straight out of the box.
- Typed `tools/call` helpers for `create_sandbox`, `exec_in_sandbox`, `checkpoint_sandbox`, `fork_sandbox`, `sleep_sandbox`, `wake_sandbox`, and `delete_sandbox`.
- Includes `rmcp_transport_snippet()` for projects depending directly on `rmcp::transport::StreamableHttpClientTransportConfig`.

## Live E2E Verified (`https://chronovm.com/mcp`)
- Zero-auth `connect()`: `133.0 ms` (`server="chronovm"`)
- `list_tools()` / `list_resources()` / `list_prompts()`: `60.4 ms` (`16` tools, `39` resources, `7` prompts)
- `playground_swarm_merge()`: `59.1 ms`
- `cargo test`: `30/30` passed · `cargo clippy --all-targets -- -D warnings`: `0` warnings

## Quickstart

```rust,no_run
use rmcp_chronovm_client::RmcpChronoVMClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = RmcpChronoVMClient::zero_auth()?;
    let info = client.connect().await?;
    println!("Connected to {} ({})", info.name, info.protocol_version);

    let tools = client.list_tools().await?;
    println!("Discovered {} MCP tools", tools.len());

    let swarm = client.playground_swarm_merge().await?;
    println!("Live swarm merge proof: {swarm}");

    client.close().await?;
    Ok(())
}
```
