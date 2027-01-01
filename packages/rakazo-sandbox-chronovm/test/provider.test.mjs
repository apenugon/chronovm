import assert from "node:assert/strict";
import test from "node:test";
import { createChronoVMRakazoSdk, ChronoVMRateLimitError } from "../dist/index.js";

test("create, exec, binary file roundtrip, status-aware connect, pause, and kill", async () => {
  const calls = [];
  let status = "running";
  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(init.body) : undefined;
    calls.push({ method, url, body });

    if (method === "POST" && url.endsWith("/edge/v1/sandboxes")) {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-rakazo-1", vcpus: 4 }), { status: 200 });
    }
    if (method === "GET" && url.endsWith("/edge/v1/sandboxes/sbx-rakazo-1")) {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-rakazo-1", status, vcpus: 4 }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/sleep")) {
      status = "sleeping";
      return new Response(JSON.stringify({ ok: true, status: "sleeping" }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/wake")) {
      status = "running";
      return new Response(JSON.stringify({ ok: true, status: "running" }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/exec")) {
      const cmd = body.command;
      if (cmd.includes("ls -1Ap")) {
        return new Response(JSON.stringify({ ok: true, daemon: { clean_stdout: "bin.dat\nsubdir/\n", exit_code: 0 } }), { status: 200 });
      }
      if (cmd.includes("stat -L")) {
        return new Response(JSON.stringify({ ok: true, daemon: { clean_stdout: "4 644 file\n", exit_code: 0 } }), { status: 200 });
      }
      if (cmd.startsWith("base64 ")) {
        return new Response(JSON.stringify({ ok: true, daemon: { clean_stdout: "AAEC/w==\n", exit_code: 0 } }), { status: 200 });
      }
      return new Response(JSON.stringify({ ok: true, daemon: { clean_stdout: "hello\n", exit_code: 0 } }), { status: 200 });
    }
    if (method === "DELETE" && url.endsWith("/edge/v1/sandboxes/sbx-rakazo-1")) {
      status = "stopped";
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };

  const sdk = createChronoVMRakazoSdk({ apiKey: "test-key", baseUrl: "https://chronovm.com", fetchImpl: mockFetch });
  const vm = await sdk.create("base", {}, "medium");
  assert.equal(vm.sandboxId, "sbx-rakazo-1");
  assert.equal(await vm.readSize(), "medium");
  assert.equal(vm.tunnel?.url(3000), "https://chronovm.com/edge/app/3000-sbx-rakazo-1/");

  // Running VM connect must NOT call /wake
  await sdk.connect("sbx-rakazo-1");
  assert.equal(calls.filter((c) => c.url.endsWith("/wake")).length, 0);

  // Binary write + read + list + getInfo
  const payload = new Uint8Array([0, 1, 2, 255]);
  await vm.files.write([{ path: "/workspace/bin.dat", data: payload.buffer }]);
  const readBack = await vm.files.read("/workspace/bin.dat", { format: "bytes" });
  assert.deepEqual(Array.from(readBack), [0, 1, 2, 255]);
  const entries = await vm.files.list("/workspace");
  assert.deepEqual(entries.map((e) => `${e.name}:${e.type}`), ["bin.dat:file", "subdir:dir"]);
  const info = await vm.files.getInfo("/workspace/bin.dat");
  assert.equal(info.size, 4);
  assert.equal(info.mode, 0o644);

  // Pause -> isRunning=false -> connect calls /wake -> kill
  await sdk.pause("sbx-rakazo-1");
  assert.equal(await sdk.isRunning("sbx-rakazo-1"), false);
  await sdk.connect("sbx-rakazo-1");
  assert.equal(calls.filter((c) => c.url.endsWith("/wake")).length, 1);
  assert.equal(await sdk.isRunning("sbx-rakazo-1"), true);
  await sdk.kill("sbx-rakazo-1");
});

test("maps HTTP 429 to RateLimitError for Rakazo SandboxRateLimitError wrapping", async () => {
  const sdk = createChronoVMRakazoSdk({
    apiKey: "test-key",
    fetchImpl: async () => new Response("rate limited", { status: 429 }),
  });
  await assert.rejects(
    () => sdk.create("base"),
    (err) => err instanceof ChronoVMRateLimitError && err.name === "RateLimitError",
  );
});
