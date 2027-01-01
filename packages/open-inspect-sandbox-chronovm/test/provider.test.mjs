import assert from "node:assert/strict";
import test from "node:test";
import { ChronoVMSandboxProvider, SandboxProviderError } from "../dist/index.js";

test("full lifecycle: create, live snapshot, restore fork, preserve-stop, status-aware resume, destroy", async () => {
  const calls = [];
  let vmStatus = "running";
  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(init.body) : undefined;
    calls.push({ method, url, body });

    if (method === "POST" && url.endsWith("/edge/v1/sandboxes")) {
      const vmId = body.template === "ckpt-oi-1" ? "sbx-fork-2" : "sbx-oi-1";
      return new Response(JSON.stringify({ ok: true, vm_id: vmId }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/checkpoint")) {
      return new Response(JSON.stringify({ ok: true, checkpoint_id: "ckpt-oi-1" }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/sleep")) {
      vmStatus = "sleeping";
      return new Response(JSON.stringify({ ok: true, status: "sleeping" }), { status: 200 });
    }
    if (method === "GET" && url.endsWith("/edge/v1/sandboxes/sbx-oi-1")) {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-oi-1", status: vmStatus }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/wake")) {
      vmStatus = "running";
      return new Response(JSON.stringify({ ok: true, status: "running" }), { status: 200 });
    }
    if (method === "DELETE") {
      vmStatus = "stopped";
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };

  const provider = new ChronoVMSandboxProvider({ apiKey: "test-key", fetchImpl: mockFetch });
  assert.equal(provider.name, "chronovm");
  assert.equal(provider.capabilities.supportsPersistentResume, true);
  assert.equal(provider.capabilities.snapshotRequiresShutdown, false);

  const created = await provider.createSandbox({
    sessionId: "sess-1",
    sandboxId: "logical-1",
    sandboxSettings: { tunnelPorts: [3000] },
  });
  assert.equal(created.providerObjectId, "sbx-oi-1");
  assert.equal(created.tunnelUrls?.["3000"], "https://chronovm.com/edge/app/3000-sbx-oi-1/");

  const snap = await provider.takeSnapshot({ providerObjectId: "sbx-oi-1", sessionId: "sess-1", reason: "checkpoint" });
  assert.equal(snap.success, true);
  assert.equal(snap.imageId, "ckpt-oi-1");
  assert.equal(snap.sourceStopped, false);

  const restored = await provider.restoreFromSnapshot({
    snapshotImageId: "ckpt-oi-1",
    sessionId: "sess-1",
    sandboxId: "logical-2",
  });
  assert.equal(restored.success, true);
  assert.equal(restored.providerObjectId, "sbx-fork-2");

  // preserve-stop -> /sleep -> resumeSandbox -> /wake -> destroy -> DELETE
  const preserved = await provider.stopSandbox({
    providerObjectId: "sbx-oi-1",
    sessionId: "sess-1",
    reason: "idle",
    intent: "preserve",
  });
  assert.equal(preserved.success, true);

  const resumed = await provider.resumeSandbox({
    providerObjectId: "sbx-oi-1",
    sessionId: "sess-1",
    sandboxId: "logical-1",
  });
  assert.equal(resumed.success, true);
  assert.equal(calls.filter((c) => c.url.endsWith("/wake")).length, 1);

  const destroyed = await provider.stopSandbox({
    providerObjectId: "sbx-oi-1",
    sessionId: "sess-1",
    reason: "complete",
    intent: "destroy",
  });
  assert.equal(destroyed.success, true);
  assert.equal(calls.filter((c) => c.method === "DELETE").length, 1);
});

test("classifies 503 as transient and 401 as permanent for circuit breaker", async () => {
  const transientProvider = new ChronoVMSandboxProvider({
    apiKey: "test-key",
    fetchImpl: async () => new Response("overloaded", { status: 503 }),
  });
  await assert.rejects(
    () => transientProvider.createSandbox({ sessionId: "s", sandboxId: "b" }),
    (err) => err instanceof SandboxProviderError && err.errorType === "transient",
  );

  const permProvider = new ChronoVMSandboxProvider({
    apiKey: "bad-key",
    fetchImpl: async () => new Response("unauthorized", { status: 401 }),
  });
  await assert.rejects(
    () => permProvider.createSandbox({ sessionId: "s", sandboxId: "b" }),
    (err) => err instanceof SandboxProviderError && err.errorType === "permanent",
  );
});
