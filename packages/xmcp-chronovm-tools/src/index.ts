/**
 * xmcp-chronovm-tools — Milestone Adapter #60.
 *
 * Zero-dependency strict TypeScript MCP tool bundle adapter for
 * basementstudio/xmcp backed by ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM
 * microVMs.
 *
 * xmcp idiom honored: tools are `{ metadata, schema, handler }` where metadata
 * carries name/description/annotations (ToolMetadata from
 * packages/xmcp/src/types/tool.ts) and handlers receive validated args and
 * return MCP content. Schemas use a zero-dep descriptor map instead of zod.
 */

export { ChronoVMClient, ChronoVMError } from './client.js';
export type {
  ChronoVMClientOptions,
  ExecResult,
  CreateSandboxResult,
  ExecCommandOptions
} from './client.js';

export { validateToolArgs, textResult } from './tool-types.js';
export type {
  ToolMetadata,
  ToolAnnotations,
  ToolSchema,
  ToolInputField,
  ToolArgs,
  ToolResult,
  ToolContentItem,
  ToolHandler,
  XmcpTool,
  ComponentMetadata
} from './tool-types.js';

export { createChronoVMToolBundle } from './tools.js';
export type { ChronoVMToolBundle, ToolBundleOptions } from './tools.js';
