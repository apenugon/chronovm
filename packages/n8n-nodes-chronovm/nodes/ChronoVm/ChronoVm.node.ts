// Copyright 2026 ChronoVM Contributors
// SPDX-License-Identifier: MIT

declare const process: { readonly env?: Record<string, string | undefined> } | undefined;

export interface N8nExecutionItem {
  json: Record<string, unknown>;
  pairedItem?: { item: number };
}

export interface N8nHttpRequestOptions {
  method: "GET" | "POST" | "DELETE";
  url: string;
  headers?: Record<string, string>;
  body?: Record<string, unknown>;
  json?: boolean;
}

export interface N8nExecuteFunctionsLike {
  getInputData(): N8nExecutionItem[];
  getNodeParameter(name: string, itemIndex: number, fallback?: unknown): unknown;
  getCredentials(type: string): Promise<Record<string, unknown> | undefined>;
  continueOnFail(): boolean;
  helpers: {
    httpRequest(options: N8nHttpRequestOptions): Promise<unknown>;
  };
}

export class ChronoVm {
  description = {
    displayName: "ChronoVM",
    name: "chronoVm",
    icon: "file:chronovm.svg",
    group: ["transform"],
    version: 1,
    subtitle: '={{$parameter["operation"]}}',
    description:
      "Run hardware-isolated bare-metal Linux 6.12 KVM microVM sandboxes (~12 ms TTI, live scaling to 32 vCPU / 64 GiB, $0/hr idle sleep)",
    defaults: {
      name: "ChronoVM",
    },
    inputs: ["main"],
    outputs: ["main"],
    usableAsTool: true,
    credentials: [
      {
        name: "chronovmApi",
        required: false,
      },
    ],
    properties: [
      {
        displayName: "Operation",
        name: "operation",
        type: "options",
        noDataExpression: true,
        options: [
          {
            name: "Create Sandbox",
            value: "createSandbox",
            description: "Provision a bare-metal Linux 6.12 KVM microVM sandbox",
            action: "Create a Linux microVM sandbox",
          },
          {
            name: "Execute Command",
            value: "execCommand",
            description: "Run a shell command inside a running microVM sandbox",
            action: "Execute a command in a sandbox",
          },
          {
            name: "Scale Sandbox",
            value: "scaleSandbox",
            description: "Live zero-reboot CPU/RAM scaling (up to 32 vCPU / 64 GiB)",
            action: "Scale a sandbox live",
          },
          {
            name: "Sleep Sandbox ($0/hr Idle)",
            value: "sleepSandbox",
            description: "Freeze running RAM + disk state at $0.00/hr idle cost",
            action: "Freeze a sandbox at $0/hr idle",
          },
          {
            name: "Wake Sandbox",
            value: "wakeSandbox",
            description: "Resume exact frozen RAM + disk state in milliseconds",
            action: "Wake a frozen sandbox",
          },
          {
            name: "Delete Sandbox",
            value: "deleteSandbox",
            description: "Stop and destroy a running microVM sandbox",
            action: "Delete a sandbox",
          },
          {
            name: "Mint Agent Trial Key (No Auth)",
            value: "mintAgentTrialKey",
            description: "Mint an instant 24-hour $0.25 trial API key (1/IP/24h)",
            action: "Mint a zero-browser 24h trial key",
          },
          {
            name: "Run Live Playground (No Auth)",
            value: "runPlayground",
            description: "Run a zero-signup bare-metal Zen 5 demo with signed receipt",
            action: "Run a live playground demo",
          },
        ],
        default: "createSandbox",
      },
      {
        displayName: "Sandbox VM ID",
        name: "vmId",
        type: "string",
        default: "",
        required: true,
        displayOptions: {
          show: {
            operation: [
              "execCommand",
              "scaleSandbox",
              "sleepSandbox",
              "wakeSandbox",
              "deleteSandbox",
            ],
          },
        },
        description: "ChronoVM sandbox identifier returned by Create Sandbox (e.g. sbx-...)",
      },
      {
        displayName: "Template",
        name: "template",
        type: "string",
        default: "base",
        displayOptions: {
          show: { operation: ["createSandbox"] },
        },
        description: "MicroVM template (e.g. base, coding-agent, smp-4vcpu)",
      },
      {
        displayName: "vCPUs",
        name: "vcpus",
        type: "number",
        default: 4,
        typeOptions: { minValue: 1, maxValue: 32 },
        displayOptions: {
          show: { operation: ["createSandbox", "scaleSandbox"] },
        },
        description: "vCPU count (1..32)",
      },
      {
        displayName: "Memory (MiB)",
        name: "memMib",
        type: "number",
        default: 4096,
        typeOptions: { minValue: 256, maxValue: 65536 },
        displayOptions: {
          show: { operation: ["createSandbox", "scaleSandbox"] },
        },
        description: "RAM in MiB (256..65536)",
      },
      {
        displayName: "Command",
        name: "cmd",
        type: "string",
        default: "uname -sr && nproc",
        required: true,
        displayOptions: {
          show: { operation: ["execCommand"] },
        },
        description: "Shell command to execute inside the isolated Linux microVM",
      },
      {
        displayName: "Timeout (Seconds)",
        name: "timeoutSecs",
        type: "number",
        default: 120,
        typeOptions: { minValue: 1, maxValue: 600 },
        displayOptions: {
          show: { operation: ["execCommand"] },
        },
        description: "Maximum command execution time in seconds",
      },
      {
        displayName: "Agent Name",
        name: "agentName",
        type: "string",
        default: "n8n-workflow",
        displayOptions: {
          show: { operation: ["mintAgentTrialKey"] },
        },
        description: "Identifier recorded for the minted 24-hour trial key",
      },
      {
        displayName: "Playground Demo",
        name: "demo",
        type: "options",
        options: [
          { name: "Parallel Swarm 3-Way Merge", value: "swarm_merge" },
          { name: "Tier-0 ChronoWasm Isolate", value: "wasm_erp" },
          { name: "ChronoGate $0/hr HITL Freeze", value: "hitl_freeze" },
        ],
        default: "swarm_merge",
        displayOptions: {
          show: { operation: ["runPlayground"] },
        },
      },
    ],
  };

  async execute(this: N8nExecuteFunctionsLike): Promise<N8nExecutionItem[][]> {
    const items = this.getInputData();
    const returnData: N8nExecutionItem[] = [];

    let creds: Record<string, unknown> | undefined;
    try {
      creds = await this.getCredentials("chronovmApi");
    } catch {
      creds = undefined;
    }

    const env = typeof process !== "undefined" && process.env ? process.env : {};
    const baseUrl = String(
      (creds && creds.baseUrl) || env.CHRONOVM_EDGE_URL || "https://chronovm.com",
    ).replace(/\/+$/, "");
    const apiKey = String((creds && creds.apiKey) || env.CHRONOVM_API_KEY || "");

    const buildHeaders = (requireAuth: boolean): Record<string, string> => {
      const headers: Record<string, string> = {
        "Content-Type": "application/json",
        Accept: "application/json",
      };
      if (apiKey) {
        headers.Authorization = `Bearer ${apiKey}`;
      } else if (requireAuth) {
        throw new Error(
          "ChronoVM API key required. Configure ChronoVM API credentials (free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=n8n_node) or run Mint Agent Trial Key first.",
        );
      }
      return headers;
    };

    for (let i = 0; i < items.length; i++) {
      try {
        const operation = String(this.getNodeParameter("operation", i, "createSandbox"));
        let response: unknown;

        if (operation === "createSandbox") {
          const template = String(this.getNodeParameter("template", i, "base"));
          const vcpus = Number(this.getNodeParameter("vcpus", i, 4));
          const memMib = Number(this.getNodeParameter("memMib", i, 4096));
          response = await this.helpers.httpRequest({
            method: "POST",
            url: `${baseUrl}/edge/v1/sandboxes`,
            headers: buildHeaders(true),
            body: { template, vcpus, memory_mb: memMib },
            json: true,
          });
        } else if (operation === "execCommand") {
          const vmId = encodeURIComponent(String(this.getNodeParameter("vmId", i, "")));
          const cmd = String(this.getNodeParameter("cmd", i, ""));
          const timeoutSecs = Number(this.getNodeParameter("timeoutSecs", i, 120));
          response = await this.helpers.httpRequest({
            method: "POST",
            url: `${baseUrl}/edge/v1/sandboxes/${vmId}/exec`,
            headers: buildHeaders(true),
            body: { cmd, timeout_secs: timeoutSecs },
            json: true,
          });
        } else if (operation === "scaleSandbox") {
          const vmId = encodeURIComponent(String(this.getNodeParameter("vmId", i, "")));
          const vcpus = Number(this.getNodeParameter("vcpus", i, 4));
          const memMib = Number(this.getNodeParameter("memMib", i, 4096));
          response = await this.helpers.httpRequest({
            method: "POST",
            url: `${baseUrl}/edge/v1/sandboxes/${vmId}/scale`,
            headers: buildHeaders(true),
            body: { vcpus, mem_mib: memMib },
            json: true,
          });
        } else if (operation === "sleepSandbox") {
          const vmId = encodeURIComponent(String(this.getNodeParameter("vmId", i, "")));
          response = await this.helpers.httpRequest({
            method: "POST",
            url: `${baseUrl}/edge/v1/sandboxes/${vmId}/sleep`,
            headers: buildHeaders(true),
            body: {},
            json: true,
          });
        } else if (operation === "wakeSandbox") {
          const vmId = encodeURIComponent(String(this.getNodeParameter("vmId", i, "")));
          response = await this.helpers.httpRequest({
            method: "POST",
            url: `${baseUrl}/edge/v1/sandboxes/${vmId}/wake`,
            headers: buildHeaders(true),
            body: {},
            json: true,
          });
        } else if (operation === "deleteSandbox") {
          const vmId = encodeURIComponent(String(this.getNodeParameter("vmId", i, "")));
          response = await this.helpers.httpRequest({
            method: "DELETE",
            url: `${baseUrl}/edge/v1/sandboxes/${vmId}`,
            headers: buildHeaders(true),
            json: true,
          });
        } else if (operation === "mintAgentTrialKey") {
          const agentName = String(this.getNodeParameter("agentName", i, "n8n-workflow"));
          response = await this.helpers.httpRequest({
            method: "POST",
            url: `${baseUrl}/edge/v1/agent/trial`,
            headers: buildHeaders(false),
            body: { agent_name: agentName },
            json: true,
          });
        } else if (operation === "runPlayground") {
          const demo = String(this.getNodeParameter("demo", i, "swarm_merge"));
          response = await this.helpers.httpRequest({
            method: "POST",
            url: `${baseUrl}/edge/playground/run`,
            headers: buildHeaders(false),
            body: { demo },
            json: true,
          });
        } else {
          throw new Error(`Unsupported ChronoVM operation: ${operation}`);
        }

        const jsonBody: Record<string, unknown> =
          response && typeof response === "object" && !Array.isArray(response)
            ? (response as Record<string, unknown>)
            : { result: response };

        returnData.push({ json: jsonBody, pairedItem: { item: i } });
      } catch (err) {
        if (this.continueOnFail()) {
          returnData.push({
            json: { error: err instanceof Error ? err.message : String(err) },
            pairedItem: { item: i },
          });
          continue;
        }
        throw err;
      }
    }

    return [returnData];
  }
}
