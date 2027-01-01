import assert from "node:assert/strict";
import test from "node:test";
import { createChronoVMDriver } from "../dist/index.js";

test("ChronoVMSandboxDriver implements Flue SandboxDriver contract", async () => {
  const calls = [];
  const fakeFetch = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method ?? "GET", body: init.body });
    const u = String(url);
    if (u.endsWith("/edge/v1/sandboxes") && init.method === "POST") {
      return new Response(JSON.stringify({ ok: true, vm_id: "sbx-flue-1" }), { status: 200 });
    }
    if (u.endsWith("/exec")) {
      const cmd = JSON.parse(String(init.body)).command;
      if (cmd.includes("base64 -w0")) {
        return new Response(JSON.stringify({ daemon: { clean_stdout: Buffer.from("flue-data").toString("base64"), exit_code: 0 } }), { status: 200 });
      }
      if (cmd.includes("stat -c")) {
        return new Response(JSON.stringify({ daemon: { clean_stdout: "regular file|9|1735689600\n", exit_code: 0 } }), { status: 200 });
      }
      if (cmd.includes("ls -1A")) {
        return new Response(JSON.stringify({ daemon: { clean_stdout: "a.ts\nb.ts\n", exit_code: 0 } }), { status: 200 });
      }
      return new Response(JSON.stringify({ daemon: { clean_stdout: "FLUE_OK\n", stderr: "", exit_code: 0 } }), { status: 200 });
    }
    if (u.endsWith("/checkpoint")) {
      return new Response(JSON.stringify({ checkpoint_id: "ck-flue-1" }), { status: 200 });
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };

  const driver = createChronoVMDriver({ apiKey: "cvm_test", fetchImpl: fakeFetch });
  await driver.writeFile("/workspace/a.ts", "flue-data");
  assert.equal(driver.sandboxId, "sbx-flue-1");

  const bytes = await driver.readFile("/workspace/a.ts");
  assert.equal(Buffer.from(bytes).toString("utf8"), "flue-data");

  const st = await driver.stat("/workspace/a.ts");
  assert.equal(st.isFile, true);
  assert.equal(st.isDirectory, false);
  assert.equal(st.size, 9);

  const entries = await driver.readdir("/workspace");
  assert.deepEqual(entries, ["a.ts", "b.ts"]);

  const res = await driver.exec("echo hi", { cwd: "/workspace", env: { FLUE: "1" }, timeoutMs: 5000 });
  assert.equal(res.exitCode, 0);
  assert.equal(res.stdout, "FLUE_OK\n");

  const ckpt = await driver.checkpoint("base");
  assert.equal(ckpt, "ck-flue-1");

  await driver.sleep();
  await driver.wake();
  await driver.destroy();
  assert.equal(driver.sandboxId, undefined);
  assert.equal(calls.at(-1)?.method, "DELETE");
});
