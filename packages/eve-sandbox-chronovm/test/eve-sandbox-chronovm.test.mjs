import test from "node:test";
import assert from "node:assert/strict";
import { createChronoVMProvider } from "../dist/index.js";

async function readStream(stream) {
  const reader = stream.getReader();
  const chunks = [];
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    chunks.push(value);
  }
  const total = chunks.reduce((n, c) => n + c.byteLength, 0);
  const out = new Uint8Array(total);
  let off = 0;
  for (const c of chunks) {
    out.set(c, off);
    off += c.byteLength;
  }
  return new TextDecoder().decode(out);
}

test("prepare, start, spawn, batched writeFiles, readFile, removePath, idle, resume, end", async () => {
  const calls = [];
  const fakeFetch = async (url, init = {}) => {
    const u = new URL(String(url));
    const body = init.body ? JSON.parse(String(init.body)) : undefined;
    calls.push([init.method, u.pathname, body]);
    let resp = { ok: true };
    if (init.method === "POST" && u.pathname === "/edge/v1/sandboxes") {
      resp = { vm_id: body?.template ? "sbx-eve-fork" : "sbx-eve-build" };
    } else if (init.method === "POST" && u.pathname.endsWith("/checkpoint")) {
      resp = { checkpoint_id: "ck-eve-1" };
    } else if (init.method === "POST" && u.pathname.endsWith("/exec")) {
      const cmd = String(body?.command ?? "");
      if (cmd.includes("missing.txt")) {
        resp = { daemon: { clean_stdout: "__CHRONOVM_ENOENT__\n", stderr: "", exit_code: 0 } };
      } else if (cmd.includes("base64 -w0")) {
        resp = { daemon: { clean_stdout: btoa("hello-eve\n"), stderr: "", exit_code: 0 } };
      } else {
        resp = { daemon: { clean_stdout: "EVE_OK\n", stderr: "", exit_code: 0 } };
      }
    }
    return new Response(JSON.stringify(resp), { status: 200 });
  };

  const provider = createChronoVMProvider({ apiKey: "cvm_test", fetchFn: fakeFetch });
  const logs = [];
  const artifact = await provider.prepare({
    isEmpty: false,
    log: (m) => logs.push(m),
    populate: async (conn) => {
      await conn.writeFiles({ files: [{ path: "/workspace/seed.txt", content: "seed" }] });
    },
  });
  assert.equal(artifact.checkpointId, "ck-eve-1");

  const sessionCtx = { session: { id: "sess-1" }, kind: "session" };
  const { connection, state } = await provider.start(sessionCtx, undefined, artifact);
  assert.equal(state.vmId, "sbx-eve-fork");

  const proc = await connection.spawn({
    command: "echo EVE_OK",
    env: { EVE_MODE: "test" },
    workingDirectory: "/workspace",
  });
  assert.equal((await proc.wait()).exitCode, 0);
  assert.equal((await readStream(proc.stdout)).trim(), "EVE_OK");

  const bytes = await connection.readFile({ path: "/workspace/seed.txt" });
  assert.equal(new TextDecoder().decode(bytes), "hello-eve\n");
  assert.equal(await connection.readFile({ path: "/workspace/missing.txt" }), null);

  await connection.removePath({ path: "/workspace/seed.txt", force: true });
  assert.equal(await connection.extensions.checkpoint("mid"), "ck-eve-1");
  await provider.onSessionIdle(sessionCtx, state);
  await provider.resume(sessionCtx, artifact, state);
  await provider.onSessionEnd(sessionCtx, state, { reason: "completed" });

  const routes = calls.map(([m, p]) => `${m} ${p}`);
  assert.ok(routes.includes("POST /edge/v1/sandboxes/sbx-eve-build/checkpoint"));
  assert.ok(routes.includes("DELETE /edge/v1/sandboxes/sbx-eve-build"));
  assert.ok(routes.includes("POST /edge/v1/sandboxes/sbx-eve-fork/sleep"));
  assert.ok(routes.includes("POST /edge/v1/sandboxes/sbx-eve-fork/wake"));
  assert.ok(routes.includes("DELETE /edge/v1/sandboxes/sbx-eve-fork"));
});
