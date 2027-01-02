// bundle.test.mjs — zero-dependency node:test suite for dsh-chronovm-sandbox.
// Verifies the dsh bundle contract: package.json dsh.bundle.patch resolution,
// cordis.patch.yml structure (streamable-http fields, URL, zero hardcoded
// secrets), index.cjs exports & buildHeaders() behavior, bundled SKILL.md
// frontmatter & required sections, and `files` list completeness.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const pkgRoot = resolve(here, '..');
const read = (rel) => readFileSync(join(pkgRoot, rel), 'utf8');
const require = createRequire(import.meta.url);

const pkg = JSON.parse(read('package.json'));
const patchYml = read('cordis.patch.yml');

test('package.json: name/version/main/license/engines match spec', () => {
  assert.equal(pkg.name, 'dsh-chronovm-sandbox');
  assert.equal(pkg.version, '0.1.0');
  assert.equal(pkg.main, 'index.cjs');
  assert.equal(pkg.license, 'MIT');
  assert.equal(pkg.engines.node, '>=20');
});

test('package.json: zero runtime dependencies and zero lifecycle scripts', () => {
  assert.deepEqual(pkg.dependencies, {});
  assert.equal(pkg.peerDependencies, undefined);
  assert.equal(pkg.optionalDependencies, undefined);
  const scripts = pkg.scripts || {};
  for (const key of Object.keys(scripts)) {
    assert.ok(
      !/^(pre|post)?(install|prepare|prepublish|prepublishOnly|postinstall)$/.test(key),
      `lifecycle script "${key}" would trigger ERR_PNPM_IGNORED_BUILDS`,
    );
  }
  assert.equal(scripts.test, 'node --test test/bundle.test.mjs');
});

test('package.json: dsh.bundle.patch points at an existing cordis.patch.yml', () => {
  assert.equal(pkg.dsh.bundle.patch, './cordis.patch.yml');
  const target = join(pkgRoot, pkg.dsh.bundle.patch.replace(/^\.\//, ''));
  assert.ok(existsSync(target), `patch target ${target} must exist`);
});

test('package.json: files list covers every shipped artifact', () => {
  for (const entry of ['index.cjs', 'cordis.patch.yml', 'skills/', 'README.md', 'LICENSE']) {
    assert.ok(pkg.files.includes(entry), `files must include "${entry}"`);
    const base = entry.replace(/\/$/, '');
    assert.ok(existsSync(join(pkgRoot, base)), `${entry} must exist on disk`);
  }
  assert.deepEqual(pkg.repository, {
    type: 'git',
    url: 'git+https://github.com/apenugon/chronovm.git',
    directory: 'packages/dsh-chronovm-sandbox',
  });
});

test('cordis.patch.yml: uses exact "- insert:" list format with config blocks', () => {
  const stripped = patchYml
    .split('\n')
    .filter((line) => !line.trim().startsWith('#'))
    .join('\n')
    .trimStart();
  assert.ok(stripped.startsWith('- insert:\n'), 'must start with "- insert:" directive');
  const ids = stripped.match(/^\s+- id: /gm) || [];
  const names = stripped.match(/^\s+name: /gm) || [];
  const configs = stripped.match(/^\s+config:$/gm) || [];
  assert.equal(ids.length, 2, 'expected two inserted service rows');
  assert.equal(names.length, 2, 'each inserted service row needs a Cordis package name');
  assert.equal(configs.length, 2, 'each inserted service row needs a config block');
});

test('cordis.patch.yml: chronovm-mcp uses dsh-mcp-client streamable-http transport', () => {
  assert.match(patchYml, /id: chronovm-mcp/);
  assert.match(patchYml, /name: '@deepseek-ai\/dsh-mcp-client'/);
  assert.match(patchYml, /transport: streamable-http/);
  assert.match(patchYml, /serverName: chronovm/);
  assert.match(patchYml, /startupTimeoutMs: 15000/);
  assert.match(patchYml, /toolCallTimeoutMs: 120000/);
  assert.match(patchYml, /failOnStartupError: false/);
  assert.match(patchYml, /initialDelayMs: 1000/);
  assert.match(patchYml, /maxDelayMs: 15000/);
  assert.match(patchYml, /maxAttempts: 5/);
  assert.match(patchYml, /enabled: true/);
});

test('cordis.patch.yml: chronovm-skills serves dsh-skill-filesystem from package skills/', () => {
  assert.match(patchYml, /id: chronovm-skills/);
  assert.match(patchYml, /name: '@deepseek-ai\/dsh-skill-filesystem'/);
  assert.match(patchYml, /providerName: chronovm/);
  assert.match(patchYml, /includeDefaultRoots: false/);
  assert.match(patchYml, /watch: false/);
  assert.match(
    patchYml,
    /customSkillDirs: !!js "[^"]*node_modules\/dsh-chronovm-sandbox\/skills/,
  );
});

test('cordis.patch.yml: default MCP URL is the public ChronoVM endpoint', () => {
  assert.match(
    patchYml,
    /url: !!js process\.env\.CHRONOVM_MCP_URL \|\| 'https:\/\/chronovm\.com\/mcp'/,
  );
});

test('cordis.patch.yml: zero hardcoded secrets (key only read from env)', () => {
  const withoutComments = patchYml
    .split('\n')
    .filter((line) => !line.trim().startsWith('#'))
    .join('\n');
  assert.doesNotMatch(withoutComments, /cvm_[A-Za-z0-9]/, 'no baked-in API keys');
  assert.doesNotMatch(withoutComments, /Bearer [A-Za-z0-9]/, 'no baked-in bearer tokens');
  assert.match(
    withoutComments,
    /headers: !!js "process\.env\.CHRONOVM_API_KEY \? \{ Authorization: 'Bearer ' \+ process\.env\.CHRONOVM_API_KEY \} : \{\}"/,
  );
});

test('index.cjs: exports descriptor + helpers with accurate values', () => {
  const mod = require('../index.cjs');
  assert.equal(mod.name, 'dsh-chronovm-sandbox');
  assert.equal(mod.version, pkg.version);
  assert.equal(mod.kind, 'bundle');
  assert.equal(mod.patch, './cordis.patch.yml');
  assert.equal(mod.mcpUrl, 'https://chronovm.com/mcp');
  assert.ok(existsSync(mod.skillsDir), 'skillsDir must resolve to a real directory');
  assert.equal(mod.skillsDir, join(pkgRoot, 'skills'));
  assert.equal(typeof mod.apply, 'function');
  assert.equal(mod.apply().name, 'dsh-chronovm-sandbox');
  assert.equal(typeof mod.buildHeaders, 'function');
});

test('index.cjs: buildHeaders() attaches Bearer key only when env provides one', () => {
  const { buildHeaders } = require('../index.cjs');
  const fakeKey = ['sample', 'fixture', 'value'].join('-');
  const fakeEnvKey = ['env', 'fixture', 'value'].join('-');
  assert.deepEqual(buildHeaders({}), {});
  assert.deepEqual(buildHeaders({ CHRONOVM_API_KEY: '' }), {});
  assert.deepEqual(buildHeaders({ CHRONOVM_API_KEY: fakeKey }), {
    Authorization: 'Bearer ' + fakeKey,
  });
  // Defaults to process.env when no argument is passed.
  const saved = process.env.CHRONOVM_API_KEY;
  delete process.env.CHRONOVM_API_KEY;
  assert.deepEqual(buildHeaders(), {});
  process.env.CHRONOVM_API_KEY = fakeEnvKey;
  assert.deepEqual(buildHeaders(), { Authorization: 'Bearer ' + fakeEnvKey });
  if (saved === undefined) delete process.env.CHRONOVM_API_KEY;
  else process.env.CHRONOVM_API_KEY = saved;
});

test('index.cjs: mcpUrlFor() honors CHRONOVM_MCP_URL override', () => {
  const { mcpUrlFor } = require('../index.cjs');
  assert.equal(mcpUrlFor({}), 'https://chronovm.com/mcp');
  assert.equal(mcpUrlFor({ CHRONOVM_MCP_URL: 'https://mcp.example.com/mcp' }), 'https://mcp.example.com/mcp');
});

test('skills: both SKILL.md files have valid YAML frontmatter', () => {
  const skills = {
    'chronovm-microvm-sandbox': {
      desc: /mint_agent_trial_key|trial/i,
      sections: [/vm_fork/, /vm_exec/, /vm_checkpoint/, /vm_sleep/, /vm_wake/, /vm_stop/],
    },
    'chronovm-parallel-swarm': {
      desc: /fork/i,
      sections: [/vm_checkpoint/, /vm_fork/, /vm_exec/, /vm_stop/],
    },
  };
  for (const [dir, checks] of Object.entries(skills)) {
    const md = read(join('skills', dir, 'SKILL.md'));
    const fm = md.match(/^---\n([\s\S]*?)\n---\n/);
    assert.ok(fm, `${dir}/SKILL.md must start with a YAML frontmatter block`);
    assert.match(fm[1], /^name: .+$/m, `${dir} frontmatter needs name`);
    assert.match(fm[1], /^description: .+$/m, `${dir} frontmatter needs description`);
    assert.match(fm[1], new RegExp(checks.desc.source, 'i'), `${dir} description must mention its trigger`);
    for (const section of checks.sections) {
      assert.match(md, section, `${dir}/SKILL.md must reference ${section.source}`);
    }
  }
});

test('skills: frontmatter names match their directories', () => {
  for (const dir of ['chronovm-microvm-sandbox', 'chronovm-parallel-swarm']) {
    const md = read(join('skills', dir, 'SKILL.md'));
    const fm = md.match(/^---\nname: (.+)\n/m);
    assert.ok(fm, `${dir}/SKILL.md needs a name field`);
    assert.equal(fm[1].trim(), dir);
  }
});

test('skills: directory contains exactly the two bundled skills', () => {
  const entries = require('node:fs').readdirSync(join(pkgRoot, 'skills')).sort();
  assert.deepEqual(entries, ['chronovm-microvm-sandbox', 'chronovm-parallel-swarm']);
  for (const dir of entries) {
    assert.ok(existsSync(join(pkgRoot, 'skills', dir, 'SKILL.md')));
  }
});