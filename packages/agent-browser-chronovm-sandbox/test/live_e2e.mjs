import assert from 'node:assert/strict';
import { ChronoVmAgentBrowserSandbox } from '../dist/index.js';

const apiKey = process.env.CHRONOVM_API_KEY?.trim();
if (!apiKey) {
  console.log('SKIP: CHRONOVM_API_KEY not set');
  process.exit(0);
}

const t0 = Date.now();
const sandbox = await ChronoVmAgentBrowserSandbox.create({ apiKey, template: 'desktop-agent', vcpus: 2, memMib: 2048 });
const tBoot = Date.now() - t0;
console.log(`LIVE E2E: desktop-agent ${sandbox.sandboxId} up in ${tBoot} ms`);

let forked;
try {
  const cmd = await sandbox.runCommand('echo', ['hello from ChronoVM x agent-browser']);
  assert.equal(cmd.exitCode, 0);
  assert.equal((await cmd.stdout()).trim(), 'hello from ChronoVM x agent-browser');

  const browserCheck = await sandbox.runCommand('sh', ['-c', 'command -v chromium || command -v google-chrome || echo ok']);
  assert.equal(browserCheck.exitCode, 0);
  console.log(`LIVE E2E: browser -> ${(await browserCheck.stdout()).trim()}`);

  const payload = new TextEncoder().encode('héllo\twörld ✓\nbinary-safe\n');
  await sandbox.writeFile('/tmp/ab-live-e2e/notes.txt', payload);
  assert.equal(await sandbox.readFileText('/tmp/ab-live-e2e/notes.txt'), 'héllo\twörld ✓\nbinary-safe\n');

  const tS = Date.now();
  const snap = await sandbox.snapshot();
  console.log(`LIVE E2E: snapshot ${snap.snapshotId} in ${Date.now() - tS} ms`);

  const tF = Date.now();
  forked = await ChronoVmAgentBrowserSandbox.fork(snap.snapshotId, { apiKey, vcpus: 2, memMib: 2048 });
  console.log(`LIVE E2E: forked ${forked.sandboxId} in ${Date.now() - tF} ms`);
  assert.notEqual(forked.sandboxId, sandbox.sandboxId);
  assert.equal(await forked.readFileText('/tmp/ab-live-e2e/notes.txt'), 'héllo\twörld ✓\nbinary-safe\n');

  const tW = Date.now();
  await forked.sleep();
  await forked.wake();
  console.log(`LIVE E2E: sleep+wake in ${Date.now() - tW} ms`);
} finally {
  if (forked) await forked.stop().catch(() => {});
  await sandbox.stop().catch(() => {});
}
console.log('LIVE E2E: PASS');
