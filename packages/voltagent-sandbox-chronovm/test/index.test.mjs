import test from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { ChronoVMSandbox } from "../dist/index.js";

test("ChronoVMSandbox matches VoltAgent WorkspaceSandbox execute, truncation, checkpoint, fork, sleep/wake, destroy", async () => {
  let count = 0;
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => {
      body += c;
    });
    req.on("end", () => {
      const parsed = body ? JSON.parse(body) : {};
      res.setHeader("Content-Type", "application/json");
      if (req.method === "POST" && req.url === "/edge/v1/sandboxes") {
        count += 1;
        const prefix = parsed.template === "ck-va-1" ? "sbx-fork" : "sbx-va";
        res.end(JSON.stringify({ vm_id: `${prefix}-${count}` }));
      } else if (req.method === "POST" && req.url?.endsWith("/exec")) {
        res.end(
          JSON.stringify({
            daemon: { exit_code: 0, clean_stdout: "VOLTAGENT_OK_1234567890", stderr: "" },
          }),
        );
      } else if (req.method === "POST" && req.url?.endsWith("/checkpoint")) {
        res.end(JSON.stringify({ daemon: { ckpt_id: "ck-va-1" } }));
      } else if (req.method === "POST" && (req.url?.endsWith("/sleep") || req.url?.endsWith("/wake"))) {
        res.end(JSON.stringify({ ok: true }));
      } else if (req.method === "DELETE") {
        res.end(JSON.stringify({ ok: true }));
      } else {
        res.statusCode = 404;
        res.end(JSON.stringify({ error: "not found" }));
      }
    });
  });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  try {
    const sbx = new ChronoVMSandbox({
      apiKey: "cvm_test",
      apiUrl: `http://127.0.0.1:${port}`,
      env: { BASE: "1" },
      cwd: "/workspace",
    });
    assert.equal(sbx.name, "chronovm");

    const r1 = await sbx.execute({
      command: "echo",
      args: ["hello world"],
      env: { EXTRA: "2" },
      maxOutputBytes: 12,
    });
    assert.equal(r1.exitCode, 0);
    assert.equal(r1.stdout, "VOLTAGENT_OK");
    assert.equal(r1.stdoutTruncated, true);
    assert.equal(r1.timedOut, false);
    assert.equal(r1.aborted, false);

    const ckpt = await sbx.checkpoint();
    assert.equal(ckpt, "ck-va-1");

    const child = sbx.fork(ckpt);
    const childId = await child.resolveSandboxId();
    assert.equal(childId, "sbx-fork-2");

    await child.sleep();
    await child.wake();
    await child.destroy();
    await sbx.destroy();
  } finally {
    server.close();
  }
});

test("ChronoVMSandbox respects pre-aborted AbortSignal", async () => {
  const ac = new AbortController();
  ac.abort();
  const sbx = new ChronoVMSandbox({ apiKey: "cvm_test", apiUrl: "http://127.0.0.1:1" });
  const r = await sbx.execute({ command: "echo hi", signal: ac.signal });
  assert.equal(r.aborted, true);
  assert.equal(r.exitCode, null);
});
