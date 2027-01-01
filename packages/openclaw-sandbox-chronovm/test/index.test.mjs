import test from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import {
  CHRONOVM_SANDBOX_BACKEND_ID,
  createChronoVMSandboxRegistration,
  registerChronoVMOpenClawPlugin,
} from "../dist/index.js";

test("registers and exercises OpenClaw SandboxBackendHandle + Manager lifecycle", async () => {
  const calls = [];
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (chunk) => {
      body += chunk;
    });
    req.on("end", () => {
      const parsed = body ? JSON.parse(body) : {};
      calls.push([req.method, req.url, parsed]);
      res.setHeader("Content-Type", "application/json");
      if (req.method === "POST" && req.url === "/edge/v1/sandboxes") {
        res.end(JSON.stringify({ vm_id: "sbx-oc-1" }));
      } else if (req.method === "POST" && req.url === "/edge/v1/sandboxes/sbx-oc-1/exec") {
        res.end(JSON.stringify({ daemon: { exit_code: 0, clean_stdout: "OPENCLAW_OK:32\n", stderr: "" } }));
      } else if (req.method === "POST" && req.url === "/edge/v1/sandboxes/sbx-oc-1/checkpoint") {
        res.end(JSON.stringify({ daemon: { ckpt_id: "ck-oc-1" } }));
      } else if (req.method === "POST" && (req.url?.endsWith("/sleep") || req.url?.endsWith("/wake"))) {
        res.end(JSON.stringify({ ok: true }));
      } else if (req.method === "GET" && req.url === "/edge/v1/sandboxes/sbx-oc-1") {
        res.end(JSON.stringify({ vm_id: "sbx-oc-1", status: "running" }));
      } else if (req.method === "DELETE" && req.url === "/edge/v1/sandboxes/sbx-oc-1") {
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
    const registered = new Map();
    registerChronoVMOpenClawPlugin(
      (id, reg) => registered.set(id, reg),
      { apiKey: "cvm_test", apiUrl: `http://127.0.0.1:${port}` },
    );
    assert.equal(registered.has(CHRONOVM_SANDBOX_BACKEND_ID), true);
    const reg = registered.get(CHRONOVM_SANDBOX_BACKEND_ID);
    assert.equal(reg.resolveWorkdir({}), "/workspace");

    const handle = await reg.factory({ sessionKey: "s1" });
    assert.equal(handle.id, "chronovm");
    assert.equal(handle.runtimeId, "sbx-oc-1");

    const spec = await handle.buildExecSpec({
      command: "echo hi",
      env: { FOO: "bar" },
      usePty: false,
    });
    assert.equal(spec.env.CHRONOVM_SANDBOX_ID, "sbx-oc-1");

    const execRes = await handle.runShellCommand({ script: "echo OPENCLAW_OK:32" });
    assert.equal(execRes.code, 0);
    assert.equal(new TextDecoder().decode(execRes.stdout).trim(), "OPENCLAW_OK:32");

    const ckpt = await handle.checkpoint();
    assert.equal(ckpt, "ck-oc-1");

    await handle.sleep();
    await handle.wake();

    const info = await reg.manager.describeRuntime({ entry: { runtimeId: "sbx-oc-1" } });
    assert.equal(info.running, true);
    assert.equal(info.configLabelMatch, true);

    await reg.manager.removeRuntime({ entry: { runtimeId: "sbx-oc-1" } });
  } finally {
    server.close();
  }
});

test("createChronoVMSandboxRegistration exports valid capabilities", () => {
  const reg = createChronoVMSandboxRegistration({ apiKey: "cvm_test" });
  assert.equal(reg.capabilities.readOnlyResourceMounts, false);
});
