import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync } from "node:child_process";
import { chronovm } from "../dist/index.js";

function createFakeTransport() {
  const created = [];
  const execCalls = [];
  const deleted = [];
  const rootDir = mkdtempSync(join(tmpdir(), "sc-cvm-fake-"));

  const transport = {
    async createSandbox(opts) {
      const vmId = `sbx-fake-${created.length + 1}`;
      created.push({ vmId, ...opts });
      return { vmId };
    },
    async exec(vmId, cmd, opts) {
      execCalls.push({ vmId, cmd, opts });
      if (opts?.signal?.aborted) {
        const err = new Error("Aborted");
        err.name = "AbortError";
        throw err;
      }
      // Execute the wrapped command inside a temporary host sandbox dir mapped to /workspace -> rootDir
      const rewritten = cmd
        .replaceAll("'/workspace'", `'${rootDir}/workspace'`)
        .replaceAll("'/workspace/", `'${rootDir}/workspace/`)
        .replaceAll("'/tmp/.sc_", `'${rootDir}/.sc_`);
      try {
        const stdout = execFileSync("sh", ["-c", rewritten], {
          encoding: "utf8",
          stdio: ["ignore", "pipe", "pipe"],
        });
        return { stdout, stderr: "", exitCode: 0 };
      } catch (e) {
        return {
          stdout: typeof e.stdout === "string" ? e.stdout : "",
          stderr: typeof e.stderr === "string" ? e.stderr : e.message,
          exitCode: typeof e.status === "number" ? e.status : 1,
        };
      }
    },
    async deleteSandbox(vmId) {
      deleted.push(vmId);
    },
  };

  return {
    transport,
    created,
    execCalls,
    deleted,
    rootDir,
    cleanup() {
      rmSync(rootDir, { recursive: true, force: true });
    },
  };
}

test("provider metadata and create() options", async () => {
  const fake = createFakeTransport();
  try {
    const provider = chronovm({
      template: "coding-agent",
      vcpus: 4,
      memMib: 8192,
      env: { FOO: "bar" },
      transport: fake.transport,
    });
    assert.equal(provider.name, "chronovm");
    assert.deepEqual(provider.env, { FOO: "bar" });

    // Internal Sandcastle create hook is attached on provider symbol/property — invoke via createSandbox-compatible lookup
    const createFn = Object.values(provider).find((v) => typeof v === "function")
      ?? provider[Object.getOwnPropertySymbols(provider).find((s) => typeof provider[s] === "function")];
    assert.ok(typeof createFn === "function", "provider should expose Sandcastle create hook");

    const handle = await createFn({ env: { FOO: "bar", HELLO: "world" } });
    assert.equal(handle.worktreePath, "/workspace/repo");
    assert.equal(handle.sandboxId, "sbx-fake-1");
    assert.equal(fake.created.length, 1);
    assert.equal(fake.created[0].template, "coding-agent");
    assert.equal(fake.created[0].vcpus, 4);
    assert.equal(fake.created[0].memMib, 8192);

    // exec with env, stdin, onLine
    const lines = [];
    const res = await handle.exec("echo \"ENV=$HELLO\"; cat", {
      stdin: "from-stdin\nsecond-line\n",
      onLine: (l) => lines.push(l),
    });
    assert.equal(res.exitCode, 0);
    assert.deepEqual(lines, ["ENV=world", "from-stdin", "second-line"]);

    // non-zero exit code propagation
    const bad = await handle.exec("exit 7");
    assert.equal(bad.exitCode, 7);

    // copyIn (directory including .git) and copyFileOut (binary round-trip)
    const srcDir = mkdtempSync(join(tmpdir(), "sc-src-"));
    const outDir = mkdtempSync(join(tmpdir(), "sc-out-"));
    try {
      mkdirSync(join(srcDir, ".git"), { recursive: true });
      writeFileSync(join(srcDir, ".git", "HEAD"), "ref: refs/heads/main\n");
      const binPayload = Buffer.from([0x00, 0x01, 0xfe, 0xff, 0x42]);
      writeFileSync(join(srcDir, "payload.bin"), binPayload);

      await handle.copyIn(srcDir, "/workspace/repo");
      await handle.copyFileOut("/workspace/repo/.git/HEAD", join(outDir, "HEAD"));
      await handle.copyFileOut("/workspace/repo/payload.bin", join(outDir, "payload.bin"));

      assert.equal(readFileSync(join(outDir, "HEAD"), "utf8"), "ref: refs/heads/main\n");
      assert.deepEqual(readFileSync(join(outDir, "payload.bin")), binPayload);

      // single-file copyIn
      const singleSrc = join(srcDir, "single.txt");
      writeFileSync(singleSrc, "hello chronovm");
      await handle.copyIn(singleSrc, "/workspace/single.txt");
      await handle.copyFileOut("/workspace/single.txt", join(outDir, "single.txt"));
      assert.equal(readFileSync(join(outDir, "single.txt"), "utf8"), "hello chronovm");
    } finally {
      rmSync(srcDir, { recursive: true, force: true });
      rmSync(outDir, { recursive: true, force: true });
    }

    // close is idempotent
    await handle.close();
    await handle.close();
    assert.deepEqual(fake.deleted, ["sbx-fake-1"]);
  } finally {
    fake.cleanup();
  }
});

test("exec honors pre-aborted and mid-flight AbortSignal", async () => {
  let killInvoked = false;
  const transport = {
    async createSandbox() {
      return { vmId: "sbx-abort-1" };
    },
    async exec(_vmId, cmd, opts) {
      if (cmd.includes("kill -9")) {
        killInvoked = true;
        return { stdout: "", stderr: "", exitCode: 0 };
      }
      return await new Promise((_resolve, reject) => {
        opts?.signal?.addEventListener("abort", () => reject(opts.signal.reason), { once: true });
      });
    },
    async deleteSandbox() {},
  };

  const provider = chronovm({ transport });
  const createFn = Object.values(provider).find((v) => typeof v === "function")
    ?? provider[Object.getOwnPropertySymbols(provider).find((s) => typeof provider[s] === "function")];
  const handle = await createFn({ env: {} });

  // Pre-aborted
  const pre = new AbortController();
  pre.abort(new Error("already-cancelled"));
  await assert.rejects(() => handle.exec("echo hi", { signal: pre.signal }), /already-cancelled/);

  // Mid-flight abort
  const mid = new AbortController();
  const p = handle.exec("sleep 30", { signal: mid.signal });
  setTimeout(() => mid.abort(new Error("mid-cancelled")), 25);
  await assert.rejects(() => p, /mid-cancelled/);
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(killInvoked, true, "abort should trigger guest process sweep");
});
