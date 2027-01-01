import assert from "node:assert/strict";
import test from "node:test";
import { createChronoVMSandbox } from "../dist/index.js";

test("ChronoVMSandboxExecutor implements OpenMA SandboxPort + command secrets + binary I/O", async () => {
  let status = "running";
  const cmds = [];
  const fakeFetch = async (url, init = {}) => {
    if (url.endsWith("/edge/v1/sandboxes") && init.method === "POST") {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-openma-1" }), { status: 200 });
    }
    if (url.endsWith("/edge/v1/sandboxes/sbx-openma-1") && (init.method ?? "GET") === "GET") {
      return new Response(JSON.stringify({ ok: true, status }), { status: 200 });
    }
    if (url.endsWith("/sleep")) {
      status = "sleeping";
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (url.endsWith("/wake")) {
      status = "running";
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (init.method === "DELETE") {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (url.endsWith("/exec")) {
      const cmd = JSON.parse(init.body).cmd;
      cmds.push(cmd);
      const out = cmd.includes("base64 -w 0")
        ? Buffer.from([0, 1, 2, 255]).toString("base64")
        : "OPENMA_OK\n";
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: out } }),
        { status: 200 },
      );
    }
    return new Response("not found", { status: 404 });
  };

  const sbx = createChronoVMSandbox({
    apiKey: "cvm_test",
    fetchImpl: fakeFetch,
  });
  assert.equal(await sbx.resolveWorkspaceRoot(), "/workspace");
  await sbx.setEnvVars({ MODE: "prod" });
  sbx.registerCommandSecrets("git", { GIT_TOKEN: "tok_123" });

  const out = await sbx.exec("git status");
  assert.equal(out, "OPENMA_OK\n");
  assert.ok(cmds[0].includes("GIT_TOKEN"));

  await sbx.exec("echo hi");
  assert.ok(!cmds[1].includes("GIT_TOKEN"));

  await sbx.writeFileBytes("bin/data.bin", new Uint8Array([0, 1, 2, 255]));
  const bytes = await sbx.readFileBytes("bin/data.bin");
  assert.deepEqual(Array.from(bytes), [0, 1, 2, 255]);

  await sbx.pause();
  assert.equal(status, "sleeping");
  await sbx.resume();
  assert.equal(status, "running");

  await sbx.destroy();
  assert.equal(sbx.id, null);
});
