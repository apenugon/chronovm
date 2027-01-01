# `agentgateway-chronovm-transport`

Pure-Rust `MCPTransport` adapter crate for **[`agentgateway/agentgateway`](https://github.com/agentgateway/agentgateway)** backed by **[ChronoVM](https://chronovm.com)** Streamable HTTP MCP (`https://chronovm.com/mcp`) and bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Dual transport mode:** direct Streamable HTTP MCP (`https://chronovm.com/mcp`) OR microVM-isolated stdio JSON-RPC inside hardware Linux 6.12 KVM microVMs
- **Mirrors `agentgateway`'s `MCPTransport` trait:** `send()`, `receive()`, `close()` (idempotent `404` OK), `IncomingRequestContext`, `UpstreamError`, plus `$0/hr` `sleep()` & `wake()`

## Quickstart

```rust
use agentgateway_chronovm_transport::{
    ChronoVMMcpTransport, ClientJsonRpcMessage, ClientRequest, IncomingRequestContext,
    MCPTransport, RequestId,
};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut transport = ChronoVMMcpTransport::from_env_with_streamable_http(true)?;
    transport.send(
        ClientJsonRpcMessage {
            jsonrpc: "2.0".into(),
            request: ClientRequest {
                id: RequestId::Number(1),
                method: "tools/list".into(),
                params: Some(json!({})),
            },
        },
        &IncomingRequestContext::empty().with_mcp_target("chronovm"),
    ).await?;
    println!("{:?}", transport.receive().await);
    transport.close().await?;
    Ok(())
}
```
