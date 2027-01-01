import assert from "node:assert/strict";
import test from "node:test";
import {
  ChronoVMLangGraphError,
  createChronoVMLangGraphTools,
  createSwarmBranchRunner,
} from "../dist/index.js";

function jsonResponse(payload, status = 200) {
  return new Response(JSON.stringify(payload), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

test("createChronoVMLangGraphTools exposes the 7 required tool names with strict schemas", () => {
  const tools = createChronoVMLangGraphTools({ apiKey: "cvm_test" });
  assert.deepEqual(
    tools.map((t) => t.name),
    [
      "chronovm_create_sandbox",
      "chronovm_exec",
      "chronovm_checkpoint",
      "chronovm_fork_swarm",
      "chronovm_sleep",
      "chronovm_wake",
      "chronovm_delete_sandbox",
    ],
  );
  for (const t of tools) {
    assert.equal(t.schema.type, "object");
    assert.equal(t.schema.additionalProperties, false);
    assert.ok(typeof t.description === "string" && t.description.length > 10);
    assert.equal(typeof t.invoke, "function");
  }
  assert.deepEqual(tools[1].schema.required, ["vmId", "cmd"]);
});

test("tool lifecycle over mocked fetch: create, exec (with __CMD_DONE__ strip), checkpoint, fork_swarm, sleep, wake, delete", async () => {
  const calls = [];
  let forkSeq = 0;
  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : undefined;
    const parsed = new URL(String(url));
    calls.push({ method, pathname: parsed.pathname, body });

    if (method === "POST" && parsed.pathname.endsWith("/edge/v1/sandboxes")) {
      // Forking from a checkpoint returns a fresh vm id.
      const isFork = typeof body?.template === "string" && body.template.startsWith("ckpt-");
      const vmId = isFork ? `sbx-fork-${++forkSeq}` : "sbx-main";
      return jsonResponse({ ok: true, vm_id: vmId, daemon: { fork_ms: 2.1 } });
    }
    if (method === "POST" && String(url).includes("/exec")) {
      // Daemon appends the __CMD_DONE__ sentinel to stdout; adapter must strip it.
      return jsonResponse({
        ok: true,
        daemon: {
          exit_code: 0,
          stdout: "hello langgraph\n__CMD_DONE__:0\n",
          stderr: "",
        },
      });
    }
    if (method === "POST" && parsed.pathname.includes("/checkpoint")) {
      if (parsed.pathname.includes("sbx-main")) {
        return jsonResponse({ ok: true, daemon: { ckpt_id: "ckpt-abc123", merkle_root: "0xdeadbeef" } });
      }
      return jsonResponse({ ok: true, daemon: { ckpt_id: "ckpt-fork" } });
    }
    if (method === "POST" && parsed.pathname.includes("/sleep")) return jsonResponse({ ok: true });
    if (method === "POST" && parsed.pathname.includes("/wake")) return jsonResponse({ ok: true });
    if (method === "DELETE") return jsonResponse({ ok: true });
    return new Response("not found", { status: 404 });
  };

  const [create, exec, checkpoint, forkSwarm, sleep, wake, del] = createChronoVMLangGraphTools({
    apiKey: "cvm_test",
    fetchImpl: mockFetch,
  });

  const created = await create.invoke({});
  assert.equal(created.ok, true);
  assert.equal(created.vmId, "sbx-main");

  const ran = await exec.invoke({ vmId: created.vmId, cmd: "echo hello langgraph" });
  assert.equal(ran.exitCode, 0);
  assert.equal(ran.stdout.trim(), "hello langgraph"); // sentinel stripped
  assert.ok(!ran.stdout.includes("__CMD_DONE__"));

  const snap = await checkpoint.invoke({ vmId: created.vmId });
  assert.equal(snap.checkpointId, "ckpt-abc123");

  const swarm = await forkSwarm.invoke({ vmId: created.vmId, count: 3 });
  assert.equal(swarm.checkpointId, "ckpt-abc123");
  assert.deepEqual(swarm.vmIds, ["sbx-fork-1", "sbx-fork-2", "sbx-fork-3"]);

  const slept = await sleep.invoke({ vmId: created.vmId });
  assert.equal(slept.ok, true);
  const woke = await wake.invoke({ vmId: created.vmId });
  assert.equal(woke.ok, true);

  const removed = await del.invoke({ vmId: created.vmId });
  assert.equal(removed.ok, true);

  // Exactly one checkpoint call per checkpointed VM: one direct tool call plus
  // exactly one base checkpoint inside fork_swarm (never once per fork).
  assert.equal(calls.filter((c) => c.pathname.includes("/checkpoint")).length, 2);
  assert.equal(
    calls.filter((c) => c.pathname.endsWith("/sbx-main/checkpoint")).length,
    2,
  );
  // 1 base create + 3 forks, and no other POSTs to the sandboxes collection.
  assert.equal(
    calls.filter((c) => c.method === "POST" && c.pathname.endsWith("/edge/v1/sandboxes")).length,
    4,
  );
});

test("delete is idempotent: 404 counts as success", async () => {
  const mockFetch = async (url, init = {}) => {
    if ((init.method ?? "GET") === "DELETE") {
      return new Response(JSON.stringify({ error: "not found" }), { status: 404 });
    }
    return jsonResponse({ ok: true });
  };
  const [, , , , , , del] = createChronoVMLangGraphTools({ apiKey: "cvm_test", fetchImpl: mockFetch });
  const res = await del.invoke({ vmId: "sbx-already-gone" });
  assert.equal(res.ok, true);
});

test("missing API key throws ChronoVMLangGraphError(401) without leaking secrets", async () => {
  const prev = process.env.CHRONOVM_API_KEY;
  delete process.env.CHRONOVM_API_KEY;
  try {
    const [, exec] = createChronoVMLangGraphTools({
      apiKey: "",
      fetchImpl: async () => jsonResponse({ ok: true }),
    });
    await assert.rejects(
      () => exec.invoke({ vmId: "sbx-1", cmd: "echo $SUPER_SECRET_TOKEN" }),
      (err) =>
        err instanceof ChronoVMLangGraphError &&
        err.status === 401 &&
        !String(err.message).includes("SUPER_SECRET_TOKEN"),
    );
  } finally {
    if (prev !== undefined) process.env.CHRONOVM_API_KEY = prev;
  }
});

test("server error message never includes the env secret from the request body", async () => {
  const [, exec] = createChronoVMLangGraphTools({
    apiKey: "cvm_test",
    fetchImpl: async () => new Response("boom", { status: 500 }),
  });
  await assert.rejects(
    () => exec.invoke({ vmId: "sbx-1", cmd: "echo secret" }),
    (err) => err instanceof ChronoVMLangGraphError && err.status === 500 && !err.message.includes("echo secret"),
  );
});

test("createSwarmBranchRunner: forks N in parallel, runs branches concurrently, cleans up in finally", async () => {
  const calls = [];
  let forkSeq = 0;
  let activeForks = 0;
  let maxConcurrentForks = 0;
  let activeBranchExecs = 0;
  let maxConcurrentBranchExecs = 0;

  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : undefined;
    calls.push({ method, url: String(url) });

    if (method === "POST" && String(url).endsWith("/edge/v1/sandboxes")) {
      activeForks += 1;
      maxConcurrentForks = Math.max(maxConcurrentForks, activeForks);
      await new Promise((r) => setTimeout(r, 5));
      activeForks -= 1;
      return jsonResponse({ ok: true, vm_id: `sbx-fork-${++forkSeq}` });
    }
    if (method === "POST" && String(url).includes("/checkpoint")) {
      return jsonResponse({ ok: true, daemon: { ckpt_id: "ckpt-swarm-1" } });
    }
    if (method === "POST" && String(url).includes("/exec")) {
      activeBranchExecs += 1;
      maxConcurrentBranchExecs = Math.max(maxConcurrentBranchExecs, activeBranchExecs);
      await new Promise((r) => setTimeout(r, 10));
      activeBranchExecs -= 1;
      const cmd = String(body?.cmd ?? "");
      return jsonResponse({
        ok: true,
        daemon: { exit_code: 0, stdout: `done:${cmd}\n__CMD_DONE__:0\n`, stderr: "" },
      });
    }
    if (method === "DELETE") return jsonResponse({ ok: true });
    return new Response("not found", { status: 404 });
  };

  const runner = createSwarmBranchRunner({ apiKey: "cvm_test", fetchImpl: mockFetch });
  const results = await runner.run({
    baseVmId: "sbx-base",
    branches: [
      { branchId: "alpha", cmd: "task-alpha", timeoutSecs: 30 },
      { branchId: "beta", cmd: "task-beta" },
      {
        branchId: "gamma",
        cmd: "task-gamma",
        mapResult: (exec) => ({ mapped: exec.exitCode === 0 ? "ok" : "err" }),
      },
    ],
  });

  assert.equal(results.length, 3);
  const byId = Object.fromEntries(results.map((r) => [r.branchId, r]));
  assert.equal(byId.alpha.exec.stdout.trim(), "done:task-alpha");
  assert.equal(byId.alpha.vmId, "sbx-fork-1");
  assert.deepEqual(byId.gamma.output, { mapped: "ok" });

  // One checkpoint for the whole swarm; forks and branch execs genuinely concurrent.
  assert.equal(calls.filter((c) => c.url.includes("/checkpoint")).length, 1);
  assert.ok(maxConcurrentForks >= 2, `expected parallel forks, saw max ${maxConcurrentForks}`);
  assert.ok(maxConcurrentBranchExecs >= 2, `expected concurrent branch execs, saw max ${maxConcurrentBranchExecs}`);

  // All 3 forked VMs deleted in finally.
  assert.equal(calls.filter((c) => c.method === "DELETE").length, 3);
});

test("createSwarmBranchRunner: cleanup runs in finally even when a branch throws, and is idempotent", async () => {
  const deleted = [];
  let forkSeq = 0;
  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    if (method === "POST" && String(url).endsWith("/edge/v1/sandboxes")) {
      return jsonResponse({ ok: true, vm_id: `sbx-fork-${++forkSeq}` });
    }
    if (method === "POST" && String(url).includes("/checkpoint")) {
      return jsonResponse({ ok: true, daemon: { ckpt_id: "ckpt-x" } });
    }
    if (method === "POST" && String(url).includes("/exec")) {
      const body = JSON.parse(String(init.body));
      if (String(body.cmd) === "explode") {
        return jsonResponse({
          ok: true,
          daemon: { exit_code: 1, stdout: "", stderr: "kaboom\n" },
        });
      }
      return jsonResponse({ ok: true, daemon: { exit_code: 0, stdout: "fine\n" } });
    }
    if (method === "DELETE") {
      deleted.push(String(url));
      // Second delete of the same VM returns 404 (idempotency check).
      return deleted.filter((d) => d === String(url)).length > 1
        ? new Response("{}", { status: 404 })
        : jsonResponse({ ok: true });
    }
    return new Response("not found", { status: 404 });
  };

  const runner = createSwarmBranchRunner({ apiKey: "cvm_test", fetchImpl: mockFetch });

  await assert.rejects(
    () =>
      runner.run({
        baseVmId: "sbx-base",
        branches: [
          { branchId: "ok-branch", cmd: "print hello" },
          {
            branchId: "bad-branch",
            cmd: "explode",
            mapResult: () => {
              throw new Error("mapResult exploded");
            },
          },
        ],
      }),
    (err) => err instanceof ChronoVMLangGraphError && err.status === 500,
  );

  // finally{} still deleted both forked VMs despite the failure.
  assert.equal(deleted.length, 2);
  assert.equal(new Set(deleted).size, 2);
});

test("createSwarmBranchRunner: empty branch list is a no-op; cleanup=false keeps VMs alive", async () => {
  const calls = [];
  const mockFetch = async (url, init = {}) => {
    const method = init.method ?? "GET";
    calls.push({ method, url: String(url) });
    if (method === "POST" && String(url).endsWith("/edge/v1/sandboxes")) {
      return jsonResponse({ ok: true, vm_id: "sbx-fork-9" });
    }
    if (method === "POST" && String(url).includes("/checkpoint")) {
      return jsonResponse({ ok: true, daemon: { ckpt_id: "ckpt-empty" } });
    }
    if (method === "POST" && String(url).includes("/exec")) {
      return jsonResponse({ ok: true, daemon: { exit_code: 0, stdout: "kept\n" } });
    }
    return new Response("{}", { status: 200 });
  };

  const runner = createSwarmBranchRunner({ apiKey: "cvm_test", fetchImpl: mockFetch });
  const none = await runner.run({ baseVmId: "sbx-base", branches: [] });
  assert.deepEqual(none, []);
  assert.equal(calls.length, 0); // no API calls at all for empty swarm

  const kept = await runner.run({
    baseVmId: "sbx-base",
    branches: [{ branchId: "keep", cmd: "hold" }],
    cleanup: false,
  });
  assert.equal(kept.length, 1);
  assert.equal(kept[0].output, "kept\n");
  assert.equal(calls.filter((c) => c.method === "DELETE").length, 0);
});

test("baseUrl defaults to https://chronovm.com and strips trailing slashes", async () => {
  const urls = [];
  const mockFetch = async (url) => {
    urls.push(String(url));
    return jsonResponse({ ok: true, vm_id: "sbx-1" });
  };
  const [create] = createChronoVMLangGraphTools({ apiKey: "cvm_test", baseUrl: "https://chronovm.com///", fetchImpl: mockFetch });
  await create.invoke({});
  assert.equal(urls[0], "https://chronovm.com/edge/v1/sandboxes");
});