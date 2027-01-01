import test from "node:test";
import assert from "node:assert/strict";
import {
  ChronoVMPiClient,
  bytesToBase64,
  createChronoVMBashOps,
  createChronoVMEditOps,
  createChronoVMReadOps,
  createChronoVMWriteOps,
  decodeUtf8,
  mapLocalPathToRemote,
  parseChronoVMFlag,
} from "../dist/client.js";

test("parseChronoVMFlag & mapLocalPathToRemote", () => {
  assert.deepEqual(parseChronoVMFlag("new"), { remoteCwd: "/workspace" });
  assert.deepEqual(parseChronoVMFlag("sbx-abc123"), {
    vmId: "sbx-abc123",
    remoteCwd: "/workspace",
  });
  assert.deepEqual(parseChronoVMFlag("sbx-abc123:/srv/app"), {
    vmId: "sbx-abc123",
    remoteCwd: "/srv/app",
  });
  assert.equal(
    mapLocalPathToRemote("/home/dev/repo/src/index.ts", "/home/dev/repo", "/workspace"),
    "/workspace/src/index.ts",
  );
});

test("mock ChronoVM Pi operations (read/write/edit/bash/checkpoint/fork/sleep)", async () => {
  const calls = [];
  const files = new Map();

  const mockFetch = async (url, init = {}) => {
    const u = String(url);
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : {};
    calls.push({ method, u, body });

    if (method === "POST" && u.endsWith("/edge/v1/sandboxes")) {
      const id = body.template ? "sbx-fork-2" : "sbx-main-1";
      return new Response(JSON.stringify({ ok: true, vm_id: id }), { status: 200 });
    }
    if (method === "POST" && u.endsWith("/checkpoint")) {
      return new Response(JSON.stringify({ ok: true, daemon: { ckpt_id: "ck-9999" } }), { status: 200 });
    }
    if (method === "POST" && (u.endsWith("/sleep") || u.endsWith("/wake"))) {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (method === "DELETE") {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (method === "POST" && u.endsWith("/exec")) {
      const cmd = String(body.command);
      if (cmd.includes("base64 -d >")) {
        const m = cmd.match(/printf '%s' '([^']*)'/);
        files.set("last", m ? m[1] : "");
        return new Response(JSON.stringify({ ok: true, daemon: { exit_code: 0, clean_stdout: "" } }), { status: 200 });
      }
      if (cmd.startsWith("base64 <")) {
        return new Response(
          JSON.stringify({ ok: true, daemon: { exit_code: 0, clean_stdout: files.get("last") ?? bytesToBase64(new Uint8Array()) } }),
          { status: 200 },
        );
      }
      if (cmd.startsWith("test -r")) {
        return new Response(JSON.stringify({ ok: true, daemon: { exit_code: 0, clean_stdout: "" } }), { status: 200 });
      }
      return new Response(
        JSON.stringify({ ok: true, daemon: { exit_code: 0, clean_stdout: "NPROC:32\n" } }),
        { status: 200 },
      );
    }
    return new Response("not found", { status: 404 });
  };

  const client = new ChronoVMPiClient({
    apiKey: "cvm_test",
    baseUrl: "https://chronovm.test",
    fetchImpl: mockFetch,
  });

  const vmId = await client.createSandbox();
  assert.equal(vmId, "sbx-main-1");

  const writeOps = createChronoVMWriteOps(client, vmId, "/workspace", "/local");
  const readOps = createChronoVMReadOps(client, vmId, "/workspace", "/local");
  const editOps = createChronoVMEditOps(client, vmId, "/workspace", "/local");
  const bashOps = createChronoVMBashOps(client, vmId, "/workspace", "/local");

  await writeOps.writeFile("/local/hello.txt", "hello zen5");
  await readOps.access("/local/hello.txt");
  const got = await editOps.readFile("/local/hello.txt");
  assert.equal(decodeUtf8(got), "hello zen5");

  const chunks = [];
  const res = await bashOps.exec("echo NPROC:32", "/local", {
    onData: (c) => chunks.push(decodeUtf8(c)),
  });
  assert.equal(res.exitCode, 0);
  assert.equal(chunks.join(""), "NPROC:32\n");

  const ckpt = await client.checkpoint(vmId);
  assert.equal(ckpt, "ck-9999");
  const forked = await client.forkFromCheckpoint(ckpt);
  assert.equal(forked, "sbx-fork-2");
  await client.sleep(forked);
  await client.deleteSandbox(forked);
});
