/**
 * xmcp-aligned tool types, re-declared for zero-dependency use.
 *
 * Mirrors basementstudio/xmcp `packages/xmcp/src/types/tool.ts`:
 * - `ToolMetadata extends ComponentMetadata` with name/description/annotations
 * - `ToolAnnotations` behavior hints (readOnlyHint, destructiveHint, ...)
 * - xmcp's file-based tool idiom: `export const schema`, `export const
 *   metadata`, `export default async function handler(...)`
 *
 * xmcp schemas are zod objects; since this bundle is zero-dep we express the
 * same shape as a plain JSON-Schema-style input map (`ToolInputField`s) plus a
 * runtime validator. Handlers still receive typed, validated arguments.
 */

export interface ToolAnnotations {
  /** Human-readable title for the tool */
  title?: string;
  /** If true, the tool does not modify its environment */
  readOnlyHint?: boolean;
  /** If true, the tool may perform destructive updates */
  destructiveHint?: boolean;
  /** If true, repeated calls with same args have no additional effect */
  idempotentHint?: boolean;
  /** If true, tool interacts with external entities */
  openWorldHint?: boolean;
  [key: string]: unknown;
}

export interface ComponentMetadata {
  /** Optional version tag for the component */
  version?: string;
  /** Optional icon reference */
  icon?: string;
  [key: string]: unknown;
}

export interface ToolMetadata extends ComponentMetadata {
  /** Unique identifier for the tool */
  name: string;
  /** Human-readable description */
  description: string;
  /** Optional hints about tool behavior */
  annotations?: ToolAnnotations;
  /** Metadata for the tool. */
  _meta?: {
    ui?: Record<string, unknown>;
    [key: string]: unknown;
  };
}

/** A single input field descriptor (mirrors a zod field in xmcp schemas). */
export interface ToolInputField {
  readonly type: 'string' | 'number' | 'boolean';
  readonly description: string;
  readonly optional?: boolean;
  /** For string fields: allowed values. */
  readonly enum?: readonly string[];
  /** For number fields: inclusive bounds. */
  readonly minimum?: number;
  readonly maximum?: number;
}

/** A `{ field: descriptor }` map, xmcp's `ToolSchema` analog without zod. */
export type ToolSchema = Record<string, ToolInputField>;

/** Validated tool arguments: field name -> JSON primitive. */
export type ToolArgs = Record<string, string | number | boolean>;

/** MCP-style content block returned by handlers. */
export interface ToolContentItem {
  readonly type: 'text';
  readonly text: string;
}

export interface ToolResult {
  readonly content: readonly ToolContentItem[];
  readonly isError?: boolean;
}

/** xmcp's default-export handler signature. */
export type ToolHandler = (args: ToolArgs) => Promise<ToolResult> | ToolResult;

/**
 * An xmcp-aligned tool: metadata + schema + handler, matching the
 * `{ metadata, schema, default handler }` file idiom as a single object.
 */
export interface XmcpTool {
  readonly metadata: ToolMetadata;
  readonly schema: ToolSchema;
  readonly handler: ToolHandler;
}

/** Validate raw arguments against a `ToolSchema`. Throws on first problem. */
export function validateToolArgs(schema: ToolSchema, raw: Readonly<Record<string, unknown>>): ToolArgs {
  const out: Record<string, string | number | boolean> = {};

  for (const [field, descriptor] of Object.entries(schema)) {
    const value = raw[field];

    if (value === undefined || value === null) {
      if (descriptor.optional) continue;
      throw new Error(`Missing required argument "${field}"`);
    }

    if (typeof value !== descriptor.type) {
      throw new Error(`Argument "${field}" must be a ${descriptor.type}, got ${typeof value}`);
    }

    if (descriptor.type === 'string' && typeof value === 'string') {
      if (descriptor.enum !== undefined && !descriptor.enum.includes(value)) {
        throw new Error(`Argument "${field}" must be one of: ${descriptor.enum.join(', ')}`);
      }
    }

    if (descriptor.type === 'number' && typeof value === 'number') {
      if (descriptor.minimum !== undefined && value < descriptor.minimum) {
        throw new Error(`Argument "${field}" must be >= ${descriptor.minimum}`);
      }
      if (descriptor.maximum !== undefined && value > descriptor.maximum) {
        throw new Error(`Argument "${field}" must be <= ${descriptor.maximum}`);
      }
    }

    out[field] = value as string | number | boolean;
  }

  // Reject unknown arguments so typos fail loudly instead of being dropped.
  for (const key of Object.keys(raw)) {
    if (!Object.hasOwn(schema, key)) {
      throw new Error(`Unknown argument "${key}"`);
    }
  }

  return out;
}

/** Convenience: build MCP text content. */
export function textResult(text: string, isError = false): ToolResult {
  return { content: [{ type: 'text', text }], isError };
}
