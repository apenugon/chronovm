/**
 * dsh-chronovm-sandbox — ChronoVM bare-metal Linux microVM sandbox plugin
 * for DeepSeek Harness (dsh).
 *
 * Zero-dependency CommonJS descriptor module (same shape as
 * `dsh-evokit/integrations/dsh/index.cjs`). The `dsh` host loads this file
 * to resolve the bundle's declarative patch and runtime helpers. No external
 * dependencies, no build scripts, no native addons — `dsh plugin add` never
 * hits `ERR_PNPM_IGNORED_BUILDS`.
 */
'use strict';

const path = require('node:path');

const NAME = 'dsh-chronovm-sandbox';
const VERSION = '0.1.0';

/**
 * Default public ChronoVM Streamable HTTP MCP endpoint (hosted service).
 */
const MCP_URL = 'https://chronovm.com/mcp';

/**
 * Default MCP endpoint allowing per-user override via CHRONOVM_MCP_URL.
 * @param {Record<string, string | undefined>} [env]
 * @returns {string}
 */
function mcpUrl(env) {
  const e = env || (typeof process !== 'undefined' ? process.env : {});
  return e.CHRONOVM_MCP_URL || MCP_URL;
}

/**
 * Absolute path to the bundled skills directory (`skills/`), served by the
 * `@deepseek-ai/dsh-skill-filesystem` service registered in cordis.patch.yml.
 * @returns {string}
 */
function skillsDir() {
  return path.join(__dirname, 'skills');
}

/**
 * Build MCP request headers from an environment object.
 * Returns an empty object when no CHRONOVM_API_KEY is set so the zero-signup
 * `mint_agent_trial_key` MCP tool still works unauthenticated.
 * @param {Record<string, string | undefined>} [env]
 * @returns {Record<string, string>}
 */
function buildHeaders(env) {
  const e = env || (typeof process !== 'undefined' ? process.env : {});
  const key = e.CHRONOVM_API_KEY;
  if (!key) return {};
  return { Authorization: 'Bearer ' + key };
}

/**
 * Cordis runtime plugin entry point for DeepSeek Harness hosts that load
 * the module directly rather than applying `cordis.patch.yml`.
 * @param {unknown} [_ctx]
 * @param {Record<string, unknown>} [_config]
 */
function apply(_ctx, _config) {
  return {
    name: NAME,
    version: VERSION,
    kind: 'bundle',
    patch: './cordis.patch.yml',
    mcpUrl: mcpUrl(),
    skillsDir: skillsDir(),
  };
}

module.exports = {
  /** Package name (matches package.json#name). */
  name: NAME,
  /** Package version (matches package.json#version). */
  version: VERSION,
  /** Bundle kind recognized by `dsh plugin add`. */
  kind: 'bundle',
  /** Bundle patch descriptor (matches package.json#dsh.bundle.patch). */
  patch: './cordis.patch.yml',
  /** Default ChronoVM MCP endpoint, overridable via mcpUrl(env). */
  mcpUrl: mcpUrl(),
  /** Absolute path to bundled skills directory. */
  skillsDir: skillsDir(),
  /** Cordis runtime entry point. */
  apply,
  /** Runtime helpers. */
  buildHeaders,
  mcpUrlFor: mcpUrl,
};