#!/usr/bin/env node
/**
 * ChronoVM MCP Server — zero-dependency stdio JSON-RPC 2.0 bridge
 * Forwards MCP protocol messages to the ChronoVM cloud endpoint.
 */

const CHRONOVM_URL = process.env.CHRONOVM_MCP_URL || "https://chronovm.com/mcp";
const CHRONOVM_API_KEY = process.env.CHRONOVM_API_KEY;

// Build standard Streamable HTTP MCP 2025-06-18 headers (Bearer token optional)
const headers = {
  "Content-Type": "application/json",
  "Accept": "application/json, text/event-stream",
  "User-Agent": "chronovm-mcp/0.4.10",
};

if (CHRONOVM_API_KEY) {
  headers["Authorization"] = `Bearer ${CHRONOVM_API_KEY}`;
}

/**
 * Send a JSON-RPC 2.0 response to stdout (newline-delimited)
 */
function sendResponse(response) {
  const line = JSON.stringify(response) + "\n";
  process.stdout.write(line);
}

/**
 * Send a JSON-RPC 2.0 error to stdout
 */
function sendError(id, code, message, data) {
  const error = { jsonrpc: "2.0", id, error: { code, message } };
  if (data !== undefined) {
    error.error.data = data;
  }
  sendResponse(error);
}

/**
 * Forward a JSON-RPC request to the ChronoVM cloud and relay the response
 */
async function forwardRequest(request) {
  try {
    const res = await fetch(CHRONOVM_URL, {
      method: "POST",
      headers,
      body: JSON.stringify(request),
    });

    const text = await res.text();
    let parsed = null;
    try {
      parsed = JSON.parse(text);
    } catch (_) {
      parsed = null;
    }

    if (parsed && typeof parsed === "object" && "jsonrpc" in parsed) {
      return parsed;
    }

    if (!res.ok) {
      throw new Error(`HTTP ${res.status}: ${res.statusText}`);
    }

    return parsed;
  } catch (err) {
    throw new Error(`Network error: ${err.message}`);
  }
}

/**
 * Handle an incoming JSON-RPC message (request or notification)
 */
async function handleMessage(message) {
  const { id, method, params } = message;

  // Notifications have no id; just forward and ignore the response
  const isNotification = id === undefined || id === null;

  try {
    if (method === "initialize") {
      // Forward to ChronoVM cloud and propagate negotiated MCP-Protocol-Version header
      const forwarded = await forwardRequest(message);
      const pv = forwarded?.result?.protocolVersion;
      if (typeof pv === "string" && pv.length > 0) {
        headers["MCP-Protocol-Version"] = pv;
      }
      if (!isNotification) {
        sendResponse(forwarded);
      }
      return;
    }

    if (method === "notifications/initialized") {
      // No-op or forward depending on server behavior
      if (!isNotification) {
        sendResponse({ jsonrpc: "2.0", id, result: {} });
      }
      return;
    }

    if (method === "ping") {
      // Standard ping: respond with empty result
      if (!isNotification) {
        sendResponse({ jsonrpc: "2.0", id, result: {} });
      }
      return;
    }

    if (method === "tools/list") {
      // Forward to ChronoVM cloud
      const forwarded = await forwardRequest(message);
      if (!isNotification) {
        sendResponse(forwarded);
      }
      return;
    }

    if (method === "tools/call") {
      // Forward to ChronoVM cloud
      const forwarded = await forwardRequest(message);
      if (!isNotification) {
        sendResponse(forwarded);
      }
      return;
    }

    // Unknown method: try forwarding
    const forwarded = await forwardRequest(message);
    if (!isNotification) {
      sendResponse(forwarded);
    }
  } catch (err) {
    process.stderr.write(`[chronovm-mcp] Error handling ${method}: ${err.message}\n`);
    if (!isNotification) {
      sendError(id, -32603, err.message);
    }
  }
}

/**
 * Read stdin line-by-line and process JSON-RPC messages
 */
async function main() {
  let buffer = "";
  let stdinEnded = false;
  const pending = new Set();

  function maybeExit() {
    if (stdinEnded && pending.size === 0) {
      process.exit(0);
    }
  }

  function dispatchLine(line) {
    if (line.length === 0) return;
    try {
      const message = JSON.parse(line);
      const task = handleMessage(message)
        .catch((err) => {
          process.stderr.write(`[chronovm-mcp] Unhandled error: ${err.message}\n`);
        })
        .finally(() => {
          pending.delete(task);
          maybeExit();
        });
      pending.add(task);
    } catch (err) {
      process.stderr.write(`[chronovm-mcp] JSON parse error on line: ${line}\n`);
    }
  }

  process.stdin.setEncoding("utf8");

  process.stdin.on("data", (chunk) => {
    buffer += chunk;

    // Process complete lines
    let newlineIndex;
    while ((newlineIndex = buffer.indexOf("\n")) !== -1) {
      const line = buffer.slice(0, newlineIndex).trim();
      buffer = buffer.slice(newlineIndex + 1);
      dispatchLine(line);
    }
  });

  process.stdin.on("end", () => {
    if (buffer.trim().length > 0) {
      dispatchLine(buffer.trim());
      buffer = "";
    }
    stdinEnded = true;
    maybeExit();
  });

  process.stdin.on("error", (err) => {
    process.stderr.write(`[chronovm-mcp] stdin error: ${err.message}\n`);
    process.exit(1);
  });

  // Log startup to stderr
  process.stderr.write(`[chronovm-mcp] ChronoVM MCP Server started\n`);
  process.stderr.write(`[chronovm-mcp] Endpoint: ${CHRONOVM_URL}\n`);
  process.stderr.write(`[chronovm-mcp] API Key: ${CHRONOVM_API_KEY ? "set" : "not set"}\n`);
}

main().catch((err) => {
  process.stderr.write(`[chronovm-mcp] Fatal error: ${err.message}\n`);
  process.exit(1);
});