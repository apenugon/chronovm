import assert from "node:assert/strict";
import test from "node:test";
import { ChronoVMOmegaError, createChronoVMBackend } from "../dist/index.js";

test("createChronoVMBackend satisfies HostedBackend lifecycle, binary I/O, snapshot, fork & idempotent remove", async () => {
  const calls = [];
  let forkIdx = 0;
  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : undefined;
    calls.push({ method, url: String(url), body });

    if (method === "POST" && String(url).endsWith("/edge/v1/sandboxes")) {
      const vmId = body?.template === "ckpt-omega-1" ? `sbx-fork-${++forkIdx}` : "sbx-root";
      return new Response(JSON.stringify({ ok: true, vm_id: vmId }), { status: 200 });
    }
    if (method === "POST" && String(url).includes("/exec")) {
      const cmd = String(body?.cmd ?? "");
      const m = cmd.match(/printf '%s' '([^']+)' \| base64 -d \| sh/);
      const decoded = m ? Buffer.from(m[1], "base64").toString("utf8") : cmd;
      if (decoded.includes("base64 -w 0")) {
        return new Response(
          JSON.stringify({ ok: true, daemon: { exit_code: 0, clean_stdout: Buffer.from([0, 1, 2, 255]).toString("base64") } }),
          { status: 200 },
        );
      }
      return new Response(
        JSON.stringify({ ok: true, daemon: { exit_code: 0, clean_stdout: "OMEGA_OK\n" } }),
        { status: 200 },
      );
    }
    if (method === "POST" && String(url).includes("/checkpoint")) {
      return new Response(JSON.stringify({ ok: true, daemon: { ckpt_id: "ckpt-omega-1" } }), { status: 200 });
    }
    if (method === "POST" && (String(url).includes("/sleep") || String(url).includes("/wake"))) {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (method === "DELETE") {
      // Test idempotent 404 handling on second delete
      const status = String(url).endsWith("/sbx-gone") ? 404 : 200;
      return new Response(JSON.stringify({ ok: status === 200 }), { status });
    }
    return new Response("not found", { status: 404 });
  };

  const b = createChronoVMBackend({ apiKey: "cvm_test", fetchImpl: mockFetch });
  assert.equal(b.service, "chronovm");
  assert.equal(b.networkBlocked, false);

  const id = await b.create();
  assert.equal(id, "sbx-root");

  const res = await b.run(id, { script: "echo $MY_SECRET", env: { MY_SECRET: "tok_123" }, timeoutSec: 10 });
  assert.equal(res.exitCode, 0);
  assert.equal(res.output.trim(), "OMEGA_OK");

  await b.writeFile(id, "/workspace/bin.dat", new Uint8Array([0, 1, 2, 255]));
  const bytes = await b.readFile(id, "/workspace/bin.dat");
  assert.deepEqual(Array.from(bytes), [0, 1, 2, 255]);

  await b.pause(id);
  await b.resume(id);

  const snap = await b.snapshot(id, { name: "before-branch" });
  assert.equal(snap.id, "ckpt-omega-1");
  const forks = await b.fork(id, { snapshotId: snap.id, count: 2 });
  assert.deepEqual(forks, ["sbx-fork-1", "sbx-fork-2"]);

  await b.remove(id);
  await b.remove("sbx-gone"); // 404 must succeed per HostedBackend contract
});

test("errors never leak env secret values", async () => {
  const b = createChronoVMBackend({
    apiKey: "cvm_test",
    fetchImpl: async () => new Response("server error", { status: 500 }),
  });
  await assert.rejects(
    () => b.run("sbx-1", { script: "echo hi", env: { SUPER_SECRET: "sk-do-not-leak-999" }, timeoutSec: 5 }),
    (err) => err instanceof ChronoVMOmegaError && !err.message.includes("sk-do-not-leak-999"),
  );
});
