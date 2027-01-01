import test from "node:test";
import assert from "node:assert/strict";
import { ChronoVMExecutor } from "../dist/index.js";

test("ChronoVMExecutor implements full OpenCowork SandboxExecutor contract", async () => {
  const calls = [];
  const fakeFetch = async (url, init = {}) => {
    const u = new URL(String(url));
    const body = init.body ? JSON.parse(String(init.body)) : undefined;
    calls.push([init.method, u.pathname, body]);
    let resp = { ok: true };
    if (init.method === "POST" && u.pathname === "/edge/v1/sandboxes") {
      resp = { vm_id: "sbx-oc-1" };
    } else if (init.method === "POST" && u.pathname.endsWith("/checkpoint")) {
      resp = { checkpoint_id: "ck-oc-1" };
    } else if (init.method === "POST" && u.pathname.endsWith("/exec")) {
      const cmd = String(body?.command ?? "");
      if (cmd.includes("base64 -w0")) {
        resp = { daemon: { clean_stdout: btoa("hello-oc\n"), stderr: "", exit_code: 0 } };
      } else if (cmd.includes("os.scandir")) {
        resp = {
          daemon: {
            clean_stdout: JSON.stringify([
              { name: "a.txt", isDirectory: false, size: 9 },
              { name: "sub", isDirectory: true, size: null },
            ]),
            stderr: "",
            exit_code: 0,
          },
        };
      } else if (cmd.includes("missing.txt")) {
        resp = { daemon: { clean_stdout: "", stderr: "", exit_code: 1 } };
      } else {
        resp = { daemon: { clean_stdout: "OK\n", stderr: "", exit_code: 0 } };
      }
    }
    return new Response(JSON.stringify(resp), { status: 200 });
  };

  const exec = new ChronoVMExecutor({ apiKey: "cvm_test", fetchFn: fakeFetch });
  await exec.initialize({ workspacePath: "/workspace", env: { APP: "opencowork" } });
  assert.equal(exec.sandboxId, "sbx-oc-1");

  const r = await exec.executeCommand("echo OK");
  assert.equal(r.success, true);
  assert.equal(r.stdout.trim(), "OK");

  await exec.writeFile("/workspace/a.txt", "hello-oc\n");
  assert.equal(await exec.readFile("/workspace/a.txt"), "hello-oc\n");
  assert.equal(await exec.fileExists("/workspace/a.txt"), true);
  assert.equal(await exec.fileExists("/workspace/missing.txt"), false);

  const entries = await exec.listDirectory("/workspace");
  assert.equal(entries.length, 2);
  assert.equal(entries[0].name, "a.txt");
  assert.equal(entries[1].isDirectory, true);

  await exec.copyFile("/workspace/a.txt", "/workspace/b.txt");
  await exec.deleteFile("/workspace/b.txt");
  assert.equal(await exec.checkpoint("snap"), "ck-oc-1");
  await exec.pause();
  await exec.resume();
  await exec.shutdown();

  const routes = calls.map(([m, p]) => `${m} ${p}`);
  assert.ok(routes.includes("POST /edge/v1/sandboxes/sbx-oc-1/sleep"));
  assert.ok(routes.includes("POST /edge/v1/sandboxes/sbx-oc-1/wake"));
  assert.ok(routes.includes("DELETE /edge/v1/sandboxes/sbx-oc-1"));
});
