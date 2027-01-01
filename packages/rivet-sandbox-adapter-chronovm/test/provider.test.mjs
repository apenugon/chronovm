import assert from "node:assert/strict";
import test from "node:test";
import { chronovmProvider } from "../dist/index.js";

test("chronovmProvider implements create/connect/exec/fs/suspend/destroy and 404 no-ops", async () => {
  const calls = [];
  const fakeFetch = async (url, init = {}) => {
    calls.push({ url, method: init.method ?? "GET" });
    if (url.endsWith("/edge/v1/sandboxes") && init.method === "POST") {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-rivet-1" }), {
        status: 200,
      });
    }
    if (url.includes("missing-vm")) {
      return new Response("not found", { status: 404 });
    }
    if (url.endsWith("/edge/v1/sandboxes/sbx-rivet-1") && (init.method ?? "GET") === "GET") {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-rivet-1", status: "running" }), {
        status: 200,
      });
    }
    if (url.endsWith("/wake") || url.endsWith("/sleep") || init.method === "DELETE") {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (url.endsWith("/exec")) {
      const cmd = JSON.parse(init.body).cmd;
      const out = cmd.includes("base64 -w 0")
        ? Buffer.from("hello rivet").toString("base64")
        : cmd.includes("echo DIR")
          ? "FILE\n"
          : cmd.includes("ls -1A")
            ? "hello.txt\n"
            : cmd.includes("test -e")
              ? "YES\n"
              : "RIVET_OK\n";
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: out } }),
        { status: 200 },
      );
    }
    return new Response("not found", { status: 404 });
  };

  const provider = chronovmProvider({
    apiKey: "cvm_test",
    baseUrl: "https://chronovm.com",
    fetchImpl: fakeFetch,
  });
  const ctx = { actorId: "actor-1", client: () => ({}) };

  assert.equal(provider.name, "chronovm");
  assert.equal(provider.cwd, "/workspace");

  const id = await provider.create(ctx);
  assert.equal(id, "sbx-rivet-1");

  const sbx = await provider.connect(ctx, id);
  assert.ok(sbx);
  await sbx.writeFile("/workspace/hello.txt", "hello rivet");
  const bytes = await sbx.readFile("/workspace/hello.txt");
  assert.equal(new TextDecoder().decode(bytes), "hello rivet");
  assert.equal((await sbx.stat("/workspace/hello.txt")).isDirectory, false);
  assert.deepEqual(await sbx.readdir("/workspace"), ["hello.txt"]);
  assert.equal(await sbx.exists("/workspace/hello.txt"), true);

  const chunks = [];
  const res = await sbx.exec("echo RIVET_OK", {
    cwd: "/workspace",
    onData: (c) => chunks.push(new TextDecoder().decode(c)),
  });
  assert.equal(res.exitCode, 0);
  assert.equal(res.timedOut, false);
  assert.match(chunks.join(""), /RIVET_OK/);

  await provider.suspend?.(ctx, id);
  await provider.destroy?.(ctx, id);

  // 404 no-op contract per SandboxProvider JSDoc
  assert.equal(await provider.connect(ctx, "missing-vm"), undefined);
  await provider.suspend?.(ctx, "missing-vm");
  await provider.destroy?.(ctx, "missing-vm");
});
