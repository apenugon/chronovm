# acp-chronovm-terminal

Pure-Rust ChronoVM client-side dispatcher for
[Zed's Agent Client Protocol](https://github.com/agentclientprotocol/agent-client-protocol),
implementing the exact terminal & filesystem request/response types from
`agent-client-protocol-schema/src/v1/client.rs` on top of
**ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This is Pure-Rust crate #34 in the ChronoVM adapter ecosystem
(Adapter #34).

> [!IMPORTANT]
> ## Hosted Service Notice
>
> This dispatcher talks to the **hosted ChronoVM Edge REST service** at
> `https://chronovm.com`. A free Starter tier (no credit card) is available
> at <https://chronovm.com/studio?tab=billing>.
>
> Self-hosted Edge is also supported: set `CHRONOVM_BASE_URL` to your own
> Edge endpoint. The wire contract is identical.

## The ACP client-side contract

This crate re-declares a minimal, self-contained mirror of the upstream
contract — so downstream code can depend on this single crate without
pulling in the whole ACP workspace:

```rust
#[async_trait]
pub trait AcpClientHandler: Send + Sync {
    async fn handle_request(
        &self,
        req: AgentRequest,
    ) -> Result<ClientResponse, Error>;
}
```

with the exact upstream request/response pairs:

```rust
WriteTextFileRequest        { session_id, path, content }
  -> WriteTextFileResponse        {}
ReadTextFileRequest         { session_id, path, line: Option<u32>, limit: Option<u32> }
  -> ReadTextFileResponse         { content }
CreateTerminalRequest       { session_id, command, args, env, cwd, output_byte_limit }
  -> CreateTerminalResponse       { terminal_id }
TerminalOutputRequest       { session_id, terminal_id }
  -> TerminalOutputResponse       { output, truncated, exit_status: Option<i32> }
WaitForTerminalExitRequest  { session_id, terminal_id }
  -> WaitForTerminalExitResponse  { exit_code: Option<i32>, signal: Option<String> }
KillTerminalRequest         { session_id, terminal_id } -> KillTerminalResponse {}
ReleaseTerminalRequest      { session_id, terminal_id } -> ReleaseTerminalResponse {}
```

The `AgentRequest` enum (tagged `fs/writeTextFile`, `fs/readTextFile`,
`terminal/create`, `terminal/output`, `terminal/waitForExit`,
`terminal/kill`, `terminal/release`) and matching `ClientResponse` enum
round-trip through serde with the upstream wire shape.

[`ChronoVmAcpClient`] implements the trait and adds ChronoVM superpowers:
`checkpoint_session()`, `fork_session()`, `sleep_session()`,
`wake_session()`, `destroy_session()`.

## Quick start

```rust
use acp_chronovm_terminal::{
    AcpClientHandler, AgentRequest, ChronoVmConfig, ChronoVmAcpClient,
    CreateTerminalRequest, WriteTextFileRequest,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // From env: CHRONOVM_API_KEY (+ optional CHRONOVM_BASE_URL).
    let client = ChronoVmAcpClient::new(ChronoVmConfig::new(
        "https://chronovm.com",
        std::env::var("CHRONOVM_API_KEY")?,
    ))?;

    let session = "my-session";

    // Write a file (base64 round-trip, parent dirs created in-VM)...
    client
        .handle_request(AgentRequest::WriteTextFile(WriteTextFileRequest {
            session_id: session.into(),
            path: "/work/hello.txt".into(),
            content: "hello\n".into(),
        }))
        .await?;

    // ...and spawn a terminal inside the session's microVM.
    let resp = client
        .handle_request(AgentRequest::CreateTerminal(CreateTerminalRequest {
            session_id: session.into(),
            command: "sh".into(),
            args: vec!["-c".into(), "echo hi".into()],
            env: Default::default(),
            cwd: None,
            output_byte_limit: Some(4096),
        }))
        .await?;

    // Superpowers: checkpoint, fork, sleep/wake, destroy.
    let ckpt = client.checkpoint_session(session).await?;
    let _fork = client.fork_session(session).await?; // uses the checkpoint
    client.sleep_session(session).await?;
    client.wake_session(session).await?;
    client.destroy_session(session).await?;
    let _ = (resp, ckpt);
    Ok(())
}
```

## How terminals map onto ChronoVM

- The **first request for a `session_id`** provisions one ChronoVM microVM
  (`POST /edge/v1/sandboxes` with `{"template","vcpus","mem_mib"}`); later
  requests reuse it (per-session warm affinity).
- **Terminals** are `nohup`-backgrounded processes inside the session
  sandbox. Output is captured to `/tmp/acp-chronovm-terminals/<id>.out`,
  the exit code to `<id>.exit`, and `terminal/output` /
  `wait_for_exit` poll liveness via `kill -0 <pid>`.
- `terminal_id` values are minted adapter-side and constrained to
  `[A-Za-z0-9_-]` so they are safe in in-VM file paths.
- `output_byte_limit` truncation is applied client-side on a UTF-8-safe
  boundary with an accurate `truncated` flag.
- `read_text_file` line/limit slicing runs **in-VM** via
  `sed -n '<start>,<end>p' <path> | base64`, so huge files never cross the
  wire in full; a defensive client-side cap is applied as well.

## Wire conventions

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
  `daemon.*` only as last-resort fallback.
- **Exec**: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`,
  wrapped with the `__ACP_CVM_EXIT__:%s` sentinel footer (`%s` format, `$__rc`
  passed as an argv — never single-quoted).
- **Timeout + cd**: whenever a timeout applies, `cd <cwd> && cmd` is wrapped
  inside `timeout <secs> sh -c '<inner>'` so POSIX `timeout` never tries to
  exec the `cd` builtin directly.
- **File I/O**: base64 round-trip with `mkdir -p "$(dirname <quoted>)"`; all
  ASCII whitespace is stripped before base64 decode.
- **Checkpoint / Fork / Sleep / Wake**: singular
  `POST /edge/v1/sandboxes/{id}/checkpoint` with `{}` (parses
  `daemon.ckpt_id` with fallbacks); fork via `POST /edge/v1/sandboxes` with
  the checkpoint id as `template`; sleep/wake via `/sleep` & `/wake` with
  `{}`; destroy via `DELETE /edge/v1/sandboxes/{id}` (404 is idempotent OK).

## Testing

```bash
cargo clippy --all-targets -- -D warnings   # 0 warnings
cargo test                                  # unit/mock suite (no network)

# Live end-to-end (gated on CHRONOVM_API_KEY):
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```

The live test walks the full lifecycle — write → read (with line/limit) →
create terminal → output → wait-for-exit → release → checkpoint → fork →
sleep/wake — and ALWAYS destroys every created VM.

## Purity

- **Zero OpenSSL**: `reqwest` with `rustls-tls` only, `default-features = false`.
- **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.

## License

Apache-2.0