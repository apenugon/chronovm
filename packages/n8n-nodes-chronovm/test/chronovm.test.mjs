import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { ChronoVm } = require("../dist/nodes/ChronoVm/ChronoVm.node.js");
const { ChronoVmApi } = require("../dist/credentials/ChronoVmApi.credentials.js");

test("ChronoVmApi credential and ChronoVm node metadata conform to n8n contract", () => {
  const cred = new ChronoVmApi();
  assert.equal(cred.name, "chronovmApi");
  assert.equal(cred.test.request.url, "/edge/health");

  const node = new ChronoVm();
  assert.equal(node.description.name, "chronoVm");
  assert.equal(node.description.usableAsTool, true);
  assert.equal(node.description.icon, "file:chronovm.svg");
});

test("ChronoVm.execute routes createSandbox, execCommand, and deleteSandbox", async () => {
  const calls = [];
  const node = new ChronoVm();
  const makeCtx = (params) => ({
    getInputData: () => [{ json: {} }],
    getNodeParameter: (name, _i, fallback) => (name in params ? params[name] : fallback),
    getCredentials: async () => ({ baseUrl: "https://chronovm.com", apiKey: "cvm_test_key" }),
    continueOnFail: () => false,
    helpers: {
      httpRequest: async (opts) => {
        calls.push(opts);
        return { ok: true, vm_id: "sbx-mock-1" };
      },
    },
  });

  const [created] = await node.execute.call(
    makeCtx({ operation: "createSandbox", template: "base", vcpus: 4, memMib: 4096 }),
  );
  assert.equal(created[0].json.vm_id, "sbx-mock-1");
  assert.equal(calls[0].method, "POST");
  assert.equal(calls[0].url, "https://chronovm.com/edge/v1/sandboxes");
  assert.equal(calls[0].headers.Authorization, "Bearer cvm_test_key");

  await node.execute.call(
    makeCtx({ operation: "execCommand", vmId: "sbx-mock-1", cmd: "echo ok", timeoutSecs: 30 }),
  );
  assert.equal(calls[1].url, "https://chronovm.com/edge/v1/sandboxes/sbx-mock-1/exec");

  await node.execute.call(makeCtx({ operation: "deleteSandbox", vmId: "sbx-mock-1" }));
  assert.equal(calls[2].method, "DELETE");
  assert.equal(calls[2].url, "https://chronovm.com/edge/v1/sandboxes/sbx-mock-1");
});
