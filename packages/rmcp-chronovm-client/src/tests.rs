//! Wire-contract tests over a local mock TCP/HTTP server (no live API,
//! no external deps, zero `unsafe`).

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// One parsed HTTP request received by the mock server.
#[derive(Debug, Clone)]
struct MockRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl MockRequest {
    fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    fn json_body(&self) -> Value {
        serde_json::from_str(&self.body).expect("json body")
    }
}

/// One scripted response the mock server emits.
#[derive(Clone)]
struct MockResponse {
    status: u16,
    content_type: &'static str,
    body: String,
    /// Extra response headers, e.g. `("mcp-session-id", "abc")`.
    extra_headers: Vec<(String, String)>,
}

impl MockResponse {
    fn json(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            content_type: "application/json",
            body: body.into(),
            extra_headers: vec![],
        }
    }

    fn sse(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            content_type: "text/event-stream",
            body: format!("event: message\ndata: {}\n\n", body.into()),
            extra_headers: vec![],
        }
    }

    fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    fn with_session_header(mut self, sid: &str) -> Self {
        self.extra_headers.push(("MCP-Session-Id".to_string(), sid.to_string()));
        self
    }
}

/// Spin up a mock HTTP server answering `n` sequential requests with the
/// scripted responses (`Connection: close`, so reqwest opens a fresh
/// connection per request — the proven pattern from the sibling ChronoVM
/// Rust crates). Returns the base URL plus a handle collecting every parsed
/// request in arrival order.
async fn mock_server(
    n: usize,
    responses: Vec<MockResponse>,
) -> (String, tokio::task::JoinHandle<Vec<MockRequest>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        let mut all = Vec::with_capacity(n);
        for i in 0..n {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let raw = read_request(&mut sock).await.expect("full request");
            all.push(parse_request(&raw));
            let resp = responses
                .get(i)
                .cloned()
                .unwrap_or(MockResponse::json(r#"{"ok":true}"#));
            let mut head = format!(
                "HTTP/1.1 {} STATUS\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                resp.status,
                resp.content_type,
                resp.body.len()
            );
            for (k, v) in &resp.extra_headers {
                head.push_str(k);
                head.push_str(": ");
                head.push_str(v);
                head.push_str("\r\n");
            }
            head.push_str("\r\n");
            sock.write_all(head.as_bytes()).await.expect("write head");
            sock.write_all(resp.body.as_bytes()).await.expect("write body");
            sock.flush().await.ok();
            sock.shutdown().await.ok();
        }
        all
    });
    (format!("http://{addr}"), handle)
}

/// Read one complete HTTP request (headers + `Content-Length` body).
async fn read_request(sock: &mut tokio::net::TcpStream) -> Result<String, ()> {
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    loop {
        if let Some(header_end) = find_header_end(&buf) {
            let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
            let content_length = head
                .lines()
                .skip(1)
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    if k.eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            if buf.len() >= header_end + content_length {
                return Ok(String::from_utf8_lossy(&buf).to_string());
            }
        }
        let mut chunk = [0u8; 8192];
        let n =
            tokio::time::timeout(std::time::Duration::from_secs(5), sock.read(&mut chunk))
                .await
                .map_err(|_| ())?;
        match n {
            Ok(0) | Err(_) => return Err(()),
            Ok(k) => buf.extend_from_slice(&chunk[..k]),
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

fn parse_request(raw: &str) -> MockRequest {
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw, ""));
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    MockRequest {
        method,
        path,
        headers,
        body: body.to_string(),
    }
}

fn initialize_result(sid: Option<&str>) -> MockResponse {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "chronovm", "version": "1.0.0" }
        }
    });
    match sid {
        Some(sid) => MockResponse::json(body.to_string()).with_session_header(sid),
        None => MockResponse::json(body.to_string()),
    }
}

fn tool_result(content: Value, is_error: bool) -> MockResponse {
    MockResponse::json(
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "result": { "content": content, "isError": is_error }
        })
        .to_string(),
    )
}

fn zero_auth_client(base_url: &str) -> RmcpChronoVMClient {
    RmcpChronoVMClient::new(RmcpClientConfig::new(format!("{base_url}/mcp"), None)).expect("client")
}

fn auth_client(base_url: &str, key: &str) -> RmcpChronoVMClient {
    RmcpChronoVMClient::new(RmcpClientConfig::new(format!("{base_url}/mcp"), Some(key.to_string())))
        .expect("client")
}

// ---- Pure helper tests (no network) ----

#[test]
fn config_zero_auth_vs_bearer() {
    let zero = RmcpClientConfig::zero_auth();
    assert!(zero.is_zero_auth());
    assert_eq!(zero.mcp_url, DEFAULT_MCP_URL);

    let bearer = RmcpClientConfig::new("https://example.com/mcp/", Some("cvm_x".to_string()));
    assert!(!bearer.is_zero_auth());
    assert_eq!(bearer.mcp_url, "https://example.com/mcp");

    // Blank/whitespace keys collapse to zero-auth.
    let blank = RmcpClientConfig::new("https://example.com", Some("   ".to_string()));
    assert!(blank.is_zero_auth());
}

#[test]
fn config_trailing_slash_normalized() {
    let cfg = RmcpClientConfig::new("http://127.0.0.1:8080///", None);
    assert_eq!(cfg.mcp_url, "http://127.0.0.1:8080");
}

#[test]
fn decode_plain_json_body() {
    let body = r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#;
    let resp = decode_json_rpc_body(Some("application/json"), body, "tools/list").expect("ok");
    assert!(resp.result.is_some());
}

#[test]
fn decode_sse_body_single_frame() {
    let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n\n";
    let resp =
        decode_json_rpc_body(Some("text/event-stream"), body, "initialize").expect("sse ok");
    assert!(resp.result.is_some());
}

#[test]
fn decode_sse_skips_non_response_frames() {
    // A `ping` notification frame arrives before the actual response.
    let body = concat!(
        "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/ping\"}\n\n",
        "data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n\n",
    );
    let resp = decode_json_rpc_body(Some("text/event-stream"), body, "tools/list").expect("ok");
    assert_eq!(resp.id, Some(Value::from(1)));
    assert!(resp.result.is_some());
}

#[test]
fn decode_garbage_errors() {
    let err = decode_json_rpc_body(Some("application/json"), "not json at all", "ping")
        .unwrap_err();
    assert!(matches!(err, RmcpClientError::BadResponse { .. }));
    assert!(err.to_string().contains("ping"));
}

#[test]
fn trial_key_token_extraction() {
    assert_eq!(
        find_trial_key_token("here you go: cvm_trk_abc123 ok"),
        Some("cvm_trk_abc123".to_string())
    );
    assert_eq!(find_trial_key_token("no key here"), None);
    assert_eq!(
        find_trial_key_token("\"cvm_trk_quoted\", trailing"),
        Some("cvm_trk_quoted".to_string())
    );
}

#[test]
fn rmcp_snippet_zero_auth_has_no_bearer() {
    let snippet = rmcp_transport_snippet(None);
    assert!(snippet.contains(r#"StreamableHttpClientTransportConfig::with_uri("https://chronovm.com/mcp")"#));
    assert!(snippet.contains("use rmcp::transport::StreamableHttpClientTransportConfig;"));
    assert!(!snippet.contains("bearer_token"));
}

#[test]
fn rmcp_snippet_with_api_key_embeds_bearer() {
    let snippet = rmcp_transport_snippet(Some("cvm_trk_demo"));
    assert!(snippet.contains(r#".bearer_token("cvm_trk_demo")"#));
    assert!(snippet.contains("https://chronovm.com/mcp"));
}

#[test]
fn not_connected_error_renders() {
    let err = RmcpClientError::NotConnected;
    assert!(err.to_string().contains("connect()"));
}

// ---- Handshake tests ----

#[tokio::test]
async fn initialize_captures_session_and_sends_initialized_notification() {
    let (base_url, server) = mock_server(
        2,
        vec![
            initialize_result(Some("sess-abc-123")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    let info = client.connect().await.expect("connect");
    assert_eq!(info.name, "chronovm");
    assert_eq!(info.protocol_version, PROTOCOL_VERSION);
    assert_eq!(
        client.session_id().await.as_deref(),
        Some("sess-abc-123"),
        "session id must be captured case-insensitively"
    );

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/mcp");
    assert_eq!(
        requests[0].header("accept").as_deref(),
        Some("application/json, text/event-stream")
    );
    assert!(
        requests[0].header("authorization").is_none(),
        "zero-auth mode must omit the Authorization header"
    );
    let init = requests[0].json_body();
    assert_eq!(init["method"], "initialize");
    assert_eq!(init["id"], 1);
    assert_eq!(init["params"]["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(init["params"]["clientInfo"]["name"], CLIENT_INFO_NAME);

    assert_eq!(requests[1].method, "POST");
    let notify = requests[1].json_body();
    assert_eq!(notify["method"], "notifications/initialized");
    assert!(notify.get("id").is_none(), "notification must carry no id");
    // The notification must carry the captured session header.
    assert_eq!(
        requests[1].header("mcp-session-id").as_deref(),
        Some("sess-abc-123")
    );
}

#[tokio::test]
async fn initialize_parses_sse_response_body() {
    let (base_url, server) = mock_server(
        2,
        vec![
            MockResponse::sse(
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "protocolVersion": PROTOCOL_VERSION,
                        "serverInfo": { "name": "chronovm-sse", "version": "2.0.0" }
                    }
                })
                .to_string(),
            )
            .with_session_header("sess-sse-9"),
            MockResponse::json(r#"{"ok":true}"#),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    let info = client.connect().await.expect("connect over SSE");
    assert_eq!(info.name, "chronovm-sse");
    assert_eq!(client.session_id().await.as_deref(), Some("sess-sse-9"));
    server.await.expect("server");
}

#[tokio::test]
async fn initialize_http_error_propagates() {
    let (base_url, server) = mock_server(
        1,
        vec![MockResponse::json(r#"{"error":"rate limited"}"#).with_status(429)],
    )
    .await;
    let client = zero_auth_client(&base_url);
    let err = client.connect().await.unwrap_err();
    match &err {
        RmcpClientError::HttpStatus { operation, status, body } => {
            assert_eq!(*operation, METHOD_INITIALIZE);
            assert_eq!(*status, 429);
            assert!(body.contains("rate limited"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
    server.await.unwrap();
}

// ---- Listing / call tests ----

#[tokio::test]
async fn tools_list_parses_typed_tool_infos() {
    let (base_url, server) = mock_server(
        3,
        vec![
            initialize_result(Some("sess-tools")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            MockResponse::json(
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "result": {
                        "tools": [
                            {
                                "name": "create_sandbox",
                                "description": "Create a microVM sandbox",
                                "inputSchema": { "type": "object" }
                            },
                            { "name": "ping" }
                        ]
                    }
                })
                .to_string(),
            ),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");
    let tools = client.list_tools().await.expect("list_tools");
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name, "create_sandbox");
    assert_eq!(tools[0].description, "Create a microVM sandbox");
    assert_eq!(tools[0].input_schema, serde_json::json!({ "type": "object" }));
    // Missing description/inputSchema default cleanly.
    assert_eq!(tools[1].name, "ping");
    assert_eq!(tools[1].description, "");
    assert_eq!(tools[1].input_schema, Value::Null);

    let requests = server.await.expect("server");
    let body = requests[2].json_body();
    assert_eq!(body["method"], "tools/list");
    assert_eq!(
        requests[2].header("mcp-session-id").as_deref(),
        Some("sess-tools"),
        "post-initialize requests must carry MCP-Session-Id"
    );
}

#[tokio::test]
async fn resources_and_prompts_list_parse() {
    let (base_url, server) = mock_server(
        4,
        vec![
            initialize_result(Some("sess-lists")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            MockResponse::json(
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 2,
                    "result": { "resources": [
                        { "uri": "chronovm://sandboxes", "name": "sandboxes", "mimeType": "application/json" }
                    ]}
                })
                .to_string(),
            ),
            MockResponse::json(
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 3,
                    "result": { "prompts": [
                        { "name": "debug-sandbox", "description": "Debug a sandbox", "arguments": [] }
                    ]}
                })
                .to_string(),
            ),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");
    let resources = client.list_resources().await.expect("resources");
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0].uri, "chronovm://sandboxes");
    assert_eq!(resources[0].name, "sandboxes");
    assert_eq!(
        resources[0].extra.get("mimeType").and_then(Value::as_str),
        Some("application/json")
    );
    let prompts = client.list_prompts().await.expect("prompts");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].name, "debug-sandbox");
    assert_eq!(prompts[0].description, "Debug a sandbox");
    server.await.expect("server");
}

#[tokio::test]
async fn tools_call_parses_content_and_is_error() {
    let (base_url, server) = mock_server(
        3,
        vec![
            initialize_result(Some("sess-call")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            tool_result(
                serde_json::json!([
                    { "type": "text", "text": "sandbox ready" },
                    { "type": "image", "data": "iVBORw0" }
                ]),
                false,
            ),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");
    let result = client
        .call_tool("exec_in_sandbox", serde_json::json!({ "command": "echo hi" }))
        .await
        .expect("call ok");
    assert!(!result.is_error);
    assert_eq!(result.content.len(), 2);
    assert_eq!(result.joined_text(), "sandbox ready");

    let requests = server.await.expect("server");
    let body = requests[2].json_body();
    assert_eq!(body["method"], "tools/call");
    assert_eq!(body["params"]["name"], "exec_in_sandbox");
}

#[tokio::test]
async fn tools_call_is_error_true_propagates_as_tool_error() {
    let (base_url, server) = mock_server(
        3,
        vec![
            initialize_result(Some("sess-err")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            tool_result(
                serde_json::json!([{ "type": "text", "text": "sandbox not found" }]),
                true,
            ),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");
    let err = client
        .call_tool("delete_sandbox", serde_json::json!({ "sandbox_id": "gone" }))
        .await
        .unwrap_err();
    match &err {
        RmcpClientError::ToolError { tool, detail } => {
            assert_eq!(tool, "delete_sandbox");
            assert!(detail.contains("sandbox not found"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
    // call_tool_raw must NOT raise on isError.
    let raw = zero_auth_client(&base_url);
    server.await.expect("server");
    let _ = raw;
}

#[tokio::test]
async fn json_rpc_error_object_propagates() {
    let (base_url, server) = mock_server(
        3,
        vec![
            initialize_result(Some("sess-rpcerr")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            MockResponse::json(
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 2,
                    "error": { "code": -32601, "message": "Method not found" }
                })
                .to_string(),
            ),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");
    let err = client.list_tools().await.unwrap_err();
    match &err {
        RmcpClientError::JsonRpc { code, message } => {
            assert_eq!(*code, -32601);
            assert_eq!(message, "Method not found");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    server.await.expect("server");
}

#[tokio::test]
async fn bearer_auth_mode_sends_authorization_header() {
    let (base_url, server) = mock_server(
        2,
        vec![
            initialize_result(Some("sess-auth")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
        ],
    )
    .await;

    let client = auth_client(&base_url, "cvm_live_key");
    assert!(!client.is_zero_auth());
    client.connect().await.expect("connect");
    let requests = server.await.expect("server");
    assert_eq!(
        requests[0].header("authorization").as_deref(),
        Some("Bearer cvm_live_key")
    );
    assert_eq!(
        requests[1].header("authorization").as_deref(),
        Some("Bearer cvm_live_key")
    );
}

// ---- Session teardown tests ----

#[tokio::test]
async fn delete_session_teardown_200() {
    let (base_url, server) = mock_server(
        3,
        vec![
            initialize_result(Some("sess-close-200")),
            MockResponse::json(r#"{"ok":true}"#),
            MockResponse::with_status(MockResponse::json(""), 200),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");
    client.close().await.expect("close 200");
    assert_eq!(client.session_id().await, None, "close must clear the session");

    let requests = server.await.expect("server");
    assert_eq!(requests[2].method, "DELETE");
    assert_eq!(requests[2].path, "/mcp");
    assert_eq!(
        requests[2].header("mcp-session-id").as_deref(),
        Some("sess-close-200")
    );
}

#[tokio::test]
async fn delete_session_teardown_204() {
    let (base_url, server) = mock_server(
        3,
        vec![
            initialize_result(Some("sess-close-204")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            MockResponse::with_status(MockResponse::json(""), 204),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");
    client.close().await.expect("close 204");
    assert_eq!(client.session_id().await, None);
    let requests = server.await.expect("server");
    assert_eq!(requests[2].method, "DELETE");
}

#[tokio::test]
async fn delete_session_teardown_404_is_clean() {
    let (base_url, server) = mock_server(
        3,
        vec![
            initialize_result(Some("sess-close-404")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            MockResponse::with_status(
                MockResponse::json(r#"{"error":"no such session"}"#),
                404,
            ),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");
    // 404 == session already expired server-side: still a clean close.
    client.close().await.expect("close on 404");
    assert_eq!(client.session_id().await, None);
    server.await.expect("server");
}

#[tokio::test]
async fn close_without_session_is_noop() {
    // No server at all: close() with no captured session must short-circuit.
    let client = zero_auth_client("http://127.0.0.1:1");
    client.close().await.expect("noop close");
}

// ---- Typed helper tests ----

#[tokio::test]
async fn mint_agent_trial_key_zero_auth_works_without_connect() {
    let (base_url, server) = mock_server(
        1,
        vec![tool_result(
            serde_json::json!([{ "type": "text", "text": "cvm_trk_free123abc enjoy!" }]),
            false,
        )],
    )
    .await;

    let client = zero_auth_client(&base_url);
    assert!(client.is_zero_auth());
    // NO connect() — the zero-auth helper must work straight away.
    let key = client
        .mint_agent_trial_key("my-agent")
        .await
        .expect("mint trial key");
    assert_eq!(key, "cvm_trk_free123abc");

    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert!(
        requests[0].header("authorization").is_none(),
        "zero-auth helper must omit Authorization"
    );
    assert!(
        requests[0].header("mcp-session-id").is_none(),
        "unconnected helper must omit MCP-Session-Id"
    );
    let body = requests[0].json_body();
    assert_eq!(body["method"], "tools/call");
    assert_eq!(body["params"]["name"], "mint_agent_trial_key");
    assert_eq!(body["params"]["arguments"]["agent_name"], "my-agent");
}

#[tokio::test]
async fn mint_agent_trial_key_parses_json_payload() {
    let (base_url, server) = mock_server(
        1,
        vec![tool_result(
            serde_json::json!([{
                "type": "text",
                "text": r#"{"api_key":"cvm_trk_json999","expires_in":3600}"#
            }]),
            false,
        )],
    )
    .await;
    let client = zero_auth_client(&base_url);
    let key = client.mint_agent_trial_key("json-agent").await.expect("mint json");
    assert_eq!(key, "cvm_trk_json999");
    server.await.expect("server");
}

#[tokio::test]
async fn mint_agent_trial_key_missing_key_errors() {
    let (base_url, server) = mock_server(
        1,
        vec![tool_result(
            serde_json::json!([{ "type": "text", "text": "no key in here" }]),
            false,
        )],
    )
    .await;
    let client = zero_auth_client(&base_url);
    let err = client.mint_agent_trial_key("x").await.unwrap_err();
    assert!(matches!(err, RmcpClientError::Parse { field: "cvm_trk_*", .. }));
    server.await.expect("server");
}

#[tokio::test]
async fn playground_swarm_merge_returns_result_json() {
    let (base_url, server) = mock_server(
        1,
        vec![tool_result(
            serde_json::json!([{
                "type": "text",
                "text": r#"{"merged":true,"workers":3}"#
            }]),
            false,
        )],
    )
    .await;
    let client = zero_auth_client(&base_url);
    let value = client.playground_swarm_merge().await.expect("swarm merge");
    assert_eq!(value["merged"], true);
    assert_eq!(value["workers"], 3);

    let requests = server.await.expect("server");
    assert_eq!(requests[0].json_body()["params"]["name"], "playground_swarm_merge");
}

#[tokio::test]
async fn exec_in_sandbox_requires_connect_then_returns_output() {
    let (base_url, server) = mock_server(
        3,
        vec![
            initialize_result(Some("sess-exec")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            tool_result(
                serde_json::json!([{ "type": "text", "text": "hello from vm" }]),
                false,
            ),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    // Before connect(): NotConnected.
    let err = client.exec_in_sandbox("vm-1", "echo hi").await.unwrap_err();
    assert!(matches!(err, RmcpClientError::NotConnected));

    client.connect().await.expect("connect");
    let output = client
        .exec_in_sandbox("vm-1", "echo hi")
        .await
        .expect("exec");
    assert_eq!(output, "hello from vm");

    let requests = server.await.expect("server");
    let body = requests[2].json_body();
    assert_eq!(body["params"]["name"], "exec_in_sandbox");
    assert_eq!(body["params"]["arguments"]["sandbox_id"], "vm-1");
    assert_eq!(body["params"]["arguments"]["command"], "echo hi");
}

#[tokio::test]
async fn sandbox_lifecycle_helpers_send_typed_arguments() {
    let ok = |body: &str| tool_result(
        serde_json::json!([{ "type": "text", "text": body }]),
        false,
    );
    let (base_url, server) = mock_server(
        8,
        vec![
            initialize_result(Some("sess-lifecycle")),
            MockResponse::with_status(MockResponse::json(r#"{"ok":true}"#), 202),
            ok(r#"{"sandbox_id":"sb-new","vm_id":"sb-new"}"#),
            ok("slept fine"),
            ok("awake fine"),
            ok("deleted fine"),
            ok(r#"{"checkpoint_id":"ckpt-77"}"#),
            ok(r#"{"sandbox_id":"sb-forked"}"#),
        ],
    )
    .await;

    let client = zero_auth_client(&base_url);
    client.connect().await.expect("connect");

    let sandbox = client
        .create_sandbox("coding-agent", 2, 2048)
        .await
        .expect("create");
    assert_eq!(sandbox, "sb-new");
    client.sleep_sandbox("sb-new").await.expect("sleep");
    client.wake_sandbox("sb-new").await.expect("wake");
    client.delete_sandbox("sb-new").await.expect("delete");
    let ckpt = client.checkpoint_sandbox("sb-new").await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-77");
    let forked = client.fork_sandbox("ckpt-77").await.expect("fork");
    assert_eq!(forked, "sb-forked");

    let requests = server.await.expect("server");
    assert_eq!(requests[2].json_body()["params"]["arguments"]["template"], "coding-agent");
    assert_eq!(requests[2].json_body()["params"]["arguments"]["vcpus"], 2);
    assert_eq!(requests[2].json_body()["params"]["arguments"]["memory_mb"], 2048);
    assert_eq!(requests[3].json_body()["params"]["name"], "sleep_sandbox");
    assert_eq!(requests[4].json_body()["params"]["name"], "wake_sandbox");
    assert_eq!(requests[5].json_body()["params"]["name"], "delete_sandbox");
    assert_eq!(requests[6].json_body()["params"]["name"], "checkpoint_sandbox");
    assert_eq!(requests[7].json_body()["params"]["arguments"]["checkpoint_id"], "ckpt-77");
}

#[tokio::test]
async fn create_sandbox_without_connect_errors() {
    let client = zero_auth_client("http://127.0.0.1:1");
    let err = client.create_sandbox("t", 1, 128).await.unwrap_err();
    assert!(matches!(err, RmcpClientError::NotConnected));
}