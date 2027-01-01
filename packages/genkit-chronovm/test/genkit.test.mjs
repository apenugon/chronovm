import assert from "node:assert/strict";
import test from "node:test";
import {
  ChronoVMError,
  ChronoVMGenkitClient,
  buildChronoVMToolDefinitions,
  chronovmPlugin,
  registerChronoVMTools,
} from "../dist/index.js";

test("ChronoVMGenkitClient lifecycle (create, writeFile, readFile, exec, checkpoint, fork, sleep, delete)", async () => {
  const calls = [];
  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : undefined;
    calls.push({ method, url: String(url), body });

    if (method === "POST" && String(url).endsWith("/edge/v1/sandboxes")) {
      const vmId = body?.template === "ckpt-abc123" ? "sbx-fork-1" : "sbx-main-1";
      return new Response(
        JSON.stringify({ ok: true, vm_id: vmId, daemon: { fork_ms: 2.4, mode: "native_merkle_cow_warm_pool" } }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }
    if (method === "POST" && String(url).includes("/exec")) {
      const cmd = String(body?.cmd ?? "");
      if (cmd.startsWith("base64")) {
        return new Response(
          JSON.stringify({ ok: true, daemon: { exit_code: 0, clean_stdout: Buffer.from("hello genkit\n").toString("base64"), stderr: "" } }),
          { status: 200 },
        );
      }
      return new Response(
        JSON.stringify({ ok: true, daemon: { exit_code: 0, clean_stdout: "GENKIT_OK\n", stderr: "", elapsed_ms: 4.2 } }),
        { status: 200 },
      );
    }
    if (method === "POST" && String(url).includes("/checkpoint")) {
      return new Response(
        JSON.stringify({ ok: true, daemon: { ckpt_id: "ckpt-abc123", merkle_root: "0xdeadbeef" } }),
        { status: 200 },
      );
    }
    if (method === "POST" && String(url).includes("/sleep")) {
      return new Response(JSON.stringify({ ok: true, status: "sleeping" }), { status: 200 });
    }
    if (method === "DELETE") {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    return new Response("not found", { status: 404 });
  };

  const client = new ChronoVMGenkitClient({
    apiKey: "cvm_test_key",
    baseUrl: "https://chronovm.com",
    fetchImpl: mockFetch,
  });

  const sbx = await client.createSandbox({ template: "coding-agent", vcpus: 4, memoryMb: 4096 });
  assert.equal(sbx.vmId, "sbx-main-1");
  assert.equal(sbx.forkMs, 2.4);

  const w = await client.writeFile({ vmId: sbx.vmId, path: "/workspace/hello.txt", content: "hello genkit\n" });
  assert.equal(w.ok, true);

  const r = await client.readFile({ vmId: sbx.vmId, path: "/workspace/hello.txt" });
  assert.equal(r.content, "hello genkit\n");

  const ex = await client.exec({ vmId: sbx.vmId, cmd: "echo GENKIT_OK" });
  assert.equal(ex.exitCode, 0);
  assert.equal(ex.stdout.trim(), "GENKIT_OK");

  const ckpt = await client.checkpoint(sbx.vmId);
  assert.equal(ckpt.checkpointId, "ckpt-abc123");
  assert.equal(ckpt.merkleRoot, "0xdeadbeef");

  const forked = await client.fork({ checkpointId: ckpt.checkpointId });
  assert.equal(forked.vmId, "sbx-fork-1");

  const slept = await client.sleep(sbx.vmId);
  assert.equal(slept.status, "sleeping");

  const del = await client.deleteSandbox(sbx.vmId);
  assert.equal(del.ok, true);
  assert.equal(calls.length, 8);
});

test("registerChronoVMTools wires all 7 Genkit tools with valid JSON Schema", async () => {
  const registered = [];
  const fakeAi = {
    defineTool(config, fn) {
      registered.push({ config, fn });
      return { name: config.name, run: fn };
    },
  };
  const tools = registerChronoVMTools(fakeAi, { apiKey: "cvm_test_key" });
  assert.equal(tools.length, 7);
  assert.deepEqual(
    registered.map((r) => r.config.name),
    [
      "chronovm/createSandbox",
      "chronovm/exec",
      "chronovm/writeFile",
      "chronovm/readFile",
      "chronovm/checkpoint",
      "chronovm/fork",
      "chronovm/deleteSandbox",
    ],
  );
  for (const r of registered) {
    assert.equal(r.config.inputJsonSchema.type, "object");
  }
  const plugin = chronovmPlugin({ apiKey: "cvm_test_key" });
  assert.equal(plugin.name, "chronovm");
  assert.equal(plugin.tools.length, 7);
});

test("missing API key throws ChronoVMError(401)", async () => {
  const prev = process.env.CHRONOVM_API_KEY;
  delete process.env.CHRONOVM_API_KEY;
  try {
    const defs = buildChronoVMToolDefinitions({ apiKey: "" });
    await assert.rejects(
      () => defs[0].handler({}),
      (err) => err instanceof ChronoVMError && err.status === 401,
    );
  } finally {
    if (prev !== undefined) process.env.CHRONOVM_API_KEY = prev;
  }
});
