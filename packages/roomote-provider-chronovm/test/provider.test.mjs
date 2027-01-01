import assert from "node:assert/strict";
import test from "node:test";
import { ChronoVMRoomoteAdapter } from "../dist/index.js";

test("create, snapshot, resumeInstance, enterStandby, status-aware resumeFromStandby, destroy", async () => {
  const calls = [];
  let vmStatus = "running";
  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(init.body) : undefined;
    calls.push({ method, url, body });

    if (method === "POST" && url.endsWith("/edge/v1/sandboxes")) {
      const vmId = body.template === "ck-rm-1" ? "sbx-rm-fork" : "sbx-rm-1";
      return new Response(JSON.stringify({ ok: true, vm_id: vmId }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/checkpoint")) {
      return new Response(JSON.stringify({ ok: true, checkpoint_id: "ck-rm-1" }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/sleep")) {
      vmStatus = "sleeping";
      return new Response(JSON.stringify({ ok: true, status: "sleeping" }), { status: 200 });
    }
    if (method === "GET" && url.endsWith("/edge/v1/sandboxes/sbx-rm-1")) {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-rm-1", status: vmStatus }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/wake")) {
      vmStatus = "running";
      return new Response(JSON.stringify({ ok: true, status: "running" }), { status: 200 });
    }
    if (method === "POST" && url.endsWith("/exec")) {
      return new Response(JSON.stringify({ ok: true, daemon: { clean_stdout: "ok\n", exit_code: 0 } }), { status: 200 });
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };

  const adapter = new ChronoVMRoomoteAdapter({ apiKey: "test-key", fetchImpl: mockFetch });
  const inst = await adapter.createInstance({ ports: [3000] });
  assert.equal(inst.instanceId, "sbx-rm-1");
  assert.equal(inst.domains?.["3000"], "chronovm.com/edge/app/3000-sbx-rm-1");

  const ckpt = await adapter.createSnapshot(inst.instanceId, "snap1");
  assert.equal(ckpt, "ck-rm-1");
  const forked = await adapter.resumeInstance({ sourceSnapshotId: ckpt });
  assert.equal(forked.instanceId, "sbx-rm-fork");

  const standby = await adapter.enterStandby({ instanceId: inst.instanceId });
  assert.equal(standby.resumeHandle, "sbx-rm-1");
  assert.equal(await adapter.getInstanceStatus(inst.instanceId), "stopped");

  const resumed = await adapter.resumeFromStandby({ resumeHandle: standby.resumeHandle });
  assert.equal(resumed.status, "running");
  assert.equal(calls.filter((c) => c.url.endsWith("/wake")).length, 1);

  const out = await adapter.runCommand(inst.instanceId, "echo ok");
  assert.equal(out.exitCode, 0);
  await adapter.destroyInstance({ instanceId: inst.instanceId });
  await adapter.destroyInstance({ instanceId: forked.instanceId });
  assert.equal(calls.filter((c) => c.method === "DELETE").length, 2);
});
