/**
 * @chronovm/sdk — zero-dependency agent-framework adapters.
 *
 * Bridges the ChronoVM Edge gateway (Tracks A/B/C) into popular agent
 * tool-calling frameworks. Every adapter is pure data-in/data-out:
 * it returns plain tool descriptors plus async execute functions, so it
 * can be registered with Vercel AI SDK, the OpenAI Agents SDK, or the
 * Anthropic Claude Agent SDK without importing any of those packages.
 */
import type { Edge } from './index.js';
/** Minimal client shape accepted by the adapters (structural subset of {@link ChronoVMClient}). */
export interface ChronoVMClientLike {
    edge: Edge;
}
export interface AdapterOptions {
    /** Default org session/bearer token used by the client. */
    apiKey?: string;
    /** Prefix applied to every generated tool name. */
    toolPrefix?: string;
    /** Restrict the exported tool set to this allowlist (by suffix, e.g. `wasm_run`). */
    tools?: string[];
}
/** Generic tool descriptor: name + description + async JSON-Schema execute. */
export interface AgentTool {
    name: string;
    description: string;
    /** JSON-Schema parameter object. */
    parameters: Record<string, unknown>;
    execute: (args: Record<string, unknown>) => Promise<unknown>;
}
/** Framework registration bundles returned by each adapter. */
export interface AgentToolBundle {
    /** Tool name -> descriptor (Vercel AI SDK / Anthropic shape). */
    tools: Record<string, AgentTool>;
    /** OpenAI-style function-tool array (`{ type: 'function', function: {...} }`). */
    openaiTools: Array<{
        type: 'function';
        function: {
            name: string;
            description: string;
            parameters: Record<string, unknown>;
        };
    }>;
    /** Anthropic-style tool array (`{ name, description, input_schema }`). */
    anthropicTools: Array<{
        name: string;
        description: string;
        input_schema: Record<string, unknown>;
    }>;
}
/**
 * Vercel AI SDK adapter — register with `tools: createVercelAiTools(client).tools`.
 *
 * ```ts
 * import { generateText } from 'ai';
 * import { ChronoVMClient } from '@chronovm/sdk';
 * import { createVercelAiTools } from '@chronovm/sdk/adapters';
 *
 * const client = new ChronoVMClient({ edgeBaseUrl: 'http://127.0.0.1:8825' });
 * const { tools } = createVercelAiTools(client, {});
 * await generateText({ /* model, prompt, tools *\/ });
 * ```
 */
export declare function createVercelAiTools(client: ChronoVMClientLike, opts?: AdapterOptions): AgentToolBundle;
/**
 * OpenAI Agents SDK adapter — the `openaiTools` array is directly
 * serializable as Chat Completions / Responses API function tools.
 */
export declare function createOpenAiAgentTools(client: ChronoVMClientLike, opts?: AdapterOptions): AgentToolBundle;
/**
 * Anthropic Claude Agent SDK adapter — `anthropicTools` matches the
 * `{ name, description, input_schema }` shape accepted by the Messages API.
 */
export declare function createClaudeAgentTools(client: ChronoVMClientLike, opts?: AdapterOptions): AgentToolBundle;
export interface ChronoVMSandboxOptions {
    /** Logical sandbox identifier (used as label/prefix). */
    id?: string;
    /** ChronoVM API key; defaults to `process.env.CHRONOVM_API_KEY`. */
    apiKey?: string;
    /** ChronoVM Edge base URL; defaults to `https://chronovm.com`. */
    baseUrl?: string;
    /** MicroVM template (e.g. `base`, `smp-4vcpu`, `smp-8vcpu`). */
    template?: string;
    /** vCPU count (1..32). */
    cpus?: number;
    /** Memory in MiB (e.g. 2048, 8192). */
    memMib?: number;
}
export interface MastraCommandResult {
    success: boolean;
    stdout: string;
    stderr: string;
    exitCode: number;
    executionTimeMs: number;
}
/**
 * Mastra `WorkspaceSandbox` adapter backed by bare-metal Linux 6.12 KVM microVMs on ChronoVM.
 *
 * ```ts
 * import { Workspace } from '@mastra/core/workspace';
 * import { ChronoVMSandbox } from 'chronovm/adapters';
 *
 * const workspace = new Workspace({
 *   sandbox: new ChronoVMSandbox({ id: 'my-project', template: 'smp-4vcpu' }),
 * });
 * ```
 */
export declare class ChronoVMSandbox {
    readonly id: string;
    readonly name = "ChronoVMSandbox";
    readonly provider = "chronovm";
    status: 'stopped' | 'running' | 'error';
    private readonly apiKey;
    private readonly baseUrl;
    private readonly template;
    private readonly cpus?;
    private readonly memMib?;
    private vmId;
    constructor(options?: ChronoVMSandboxOptions);
    private req;
    start(): Promise<void>;
    executeCommand(command: string, args?: string[], options?: {
        cwd?: string;
        env?: Record<string, string>;
        timeout?: number;
    }): Promise<MastraCommandResult>;
    stop(): Promise<void>;
    destroy(): Promise<void>;
    getInfo(): {
        id: string;
        name: string;
        provider: string;
        status: string;
        vmId: string | null;
    };
}
