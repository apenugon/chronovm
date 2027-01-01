import assert from "node:assert/strict";
import test from "node:test";
import { CHRONOVM_CAPS, chronovmSandbox } from "../dist/index.js";

test("chronovmSandbox implements SandboxProvider create/exec/fs/resume/destroy", async () => {
  const calls = [];
  const fakeFetch = async (url, init = {}) => {
    calls.push({ url, method: init.method ?? "GET", body: init.body });
    if (url.endsWith("/edge/v1/sandboxes") && init.method === "POST") {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-ts-1" }), {
        status: 200,
      });
    }
    if (url.endsWith("/exec")) {
      const parsed = JSON.parse(init.body);
      const out = parsed.cmd.includes("base64 -w 0")
        ? Buffer.from("hello tanstack").toString("base64")
        : parsed.cmd.includes("test -e")
          ? "YES\n"
          : "SMP_OK:32\n";
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: out } }),
        { status: 200 },
      );
    }
    if (url.endsWith("/edge/v1/sandboxes/sbx-ts-1") && (init.method ?? "GET") === "GET") {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-ts-1", status: "running" }), {
        status: 200,
      });
    }
    if (url.endsWith("/wake") || init.method === "DELETE") {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    return new Response("not found", { status: 404 });
  };

  const provider = chronovmSandbox({
    apiKey: "cvm_test_key",
    baseUrl: "https://chronovm.com",
    fetchImpl: fakeFetch,
  });

  assert.equal(provider.name, "chronovm");
  assert.deepEqual(provider.capabilities(), CHRONOVM_CAPS);

  const handle = await provider.create({ env: { FOO: "bar" } });
  assert.equal(handle.id, "sbx-ts-1");
  assert.equal(handle.provider, "chronovm");

  const execRes = await handle.process.exec("echo SMP_OK:32");
  assert.equal(execRes.exitCode, 0);
  assert.match(execRes.stdout, /SMP_OK:32/);

  await handle.fs.write("/workspace/hello.txt", "hello tanstack");
  const content = await handle.fs.read("/workspace/hello.txt");
  assert.equal(content, "hello tanstack");
  assert.equal(await handle.fs.exists("/workspace/hello.txt"), true);

  const resumed = await provider.resume({ id: handle.id });
  assert.ok(resumed);
  assert.equal(resumed.id, "sbx-ts-1");

  await handle.destroy();
  assert.equal(calls.at(-1)?.method, "DELETE");
});
