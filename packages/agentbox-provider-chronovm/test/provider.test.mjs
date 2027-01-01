import assert from "node:assert/strict";
import test from "node:test";
import {
  SDK_API_VERSION,
  createChronoVMBackend,
  doctorChecks,
} from "../dist/index.js";

test("createChronoVMBackend implements AgentBox CloudBackend lifecycle & pause/resume", async () => {
  let vmState = "running";
  const fakeFetch = async (url, init = {}) => {
    if (url.endsWith("/edge/v1/sandboxes") && init.method === "POST") {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-abox-1" }), {
        status: 200,
      });
    }
    if (url.endsWith("/edge/v1/sandboxes/sbx-abox-1") && (init.method ?? "GET") === "GET") {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-abox-1", status: vmState }), {
        status: 200,
      });
    }
    if (url.endsWith("/sleep")) {
      vmState = "sleeping";
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (url.endsWith("/wake")) {
      vmState = "running";
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (init.method === "DELETE") {
      vmState = "stopped";
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (url.endsWith("/exec")) {
      const cmd = JSON.parse(init.body).cmd;
      const out = cmd.includes("base64 -w 0")
        ? Buffer.from("agentbox ok").toString("base64")
        : cmd.includes("ls -1Ap")
          ? "hello.txt\n"
          : "ABOX_OK\n";
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: out } }),
        { status: 200 },
      );
    }
    return new Response("not found", { status: 404 });
  };

  assert.equal(SDK_API_VERSION, 4);
  const backend = createChronoVMBackend({
    apiKey: "cvm_test",
    baseUrl: "https://chronovm.com",
    fetchImpl: fakeFetch,
  });

  const handle = await backend.provision({ cpu: 2, memoryGb: 2 });
  assert.equal(handle.id, "sbx-abox-1");
  assert.equal(await backend.state(handle), "running");

  await backend.uploadFile(handle, "/workspace/hello.txt", "agentbox ok");
  const downloaded = await backend.downloadFile(handle, "/workspace/hello.txt");
  assert.equal(new TextDecoder().decode(downloaded), "agentbox ok");

  const files = await backend.listFiles(handle, "/workspace");
  assert.deepEqual(files, [{ name: "hello.txt", path: "/workspace/hello.txt", isDirectory: false }]);

  await backend.pause(handle);
  assert.equal(await backend.state(handle), "paused");
  await backend.resume(handle);
  assert.equal(await backend.state(handle), "running");

  const preview = await backend.previewUrl(handle, 8080);
  assert.match(preview.url, /\/proxy\/8080$/);

  await backend.destroy(handle);
  assert.equal(await backend.get(handle.id), null);

  const checks = await doctorChecks();
  assert.ok(checks.length >= 2);
});
