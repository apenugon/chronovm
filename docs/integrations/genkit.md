# Google Genkit (`@genkit-ai/mcp`) + ChronoVM Bare-Metal KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_genkit) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_genkit) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_genkit) · [Cost Calculator](https://chronovm.com/?view=calculator)

Give [Google Genkit (`genkit-ai/genkit`)](https://github.com/genkit-ai/genkit) flows and Gemini/Claude/OpenAI tool calls isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** (`~80–115 ms` create, `~12–67 ms` Merkle CoW forks, 32-vCPU burst SMP, `$0/hr` auto-sleep) via Genkit's official **`@genkit-ai/mcp`** plugin (`defineMcpHost` / `defineMcpClient`) over Streamable HTTP.

## 1-Minute Setup

```bash
npm install genkit @genkit-ai/google-genai @genkit-ai/mcp @modelcontextprotocol/sdk
```

Claim a free Starter API key (**$5 credit (~330 active VM hours), no card required**, `$0/hr` auto-sleep) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=genkit).

### Authenticated Remote MicroVMs (`StreamableHTTPClientTransport`)

```ts
import { googleGenAI } from '@genkit-ai/google-genai';
import { defineMcpHost } from '@genkit-ai/mcp';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { genkit } from 'genkit';

const ai = genkit({
  plugins: [googleGenAI()],
});

const mcpHost = defineMcpHost(ai, {
  name: 'chronovm',
  mcpServers: {
    sandbox: {
      transport: new StreamableHTTPClientTransport(new URL('https://chronovm.com/mcp'), {
        requestInit: {
          headers: {
            Authorization: `Bearer ${process.env.CHRONOVM_API_KEY}`,
          },
        },
      }),
    },
  },
});

const { text } = await ai.generate({
  model: googleGenAI.model('gemini-flash-latest'),
  prompt:
    'Fork an isolated Linux microVM with vm_fork, run python3 -c "print(2**64)" via vm_exec, and return the output.',
  tools: ['chronovm:tool/*'],
});

console.log(text);
await mcpHost.close();
```

### Zero-Auth Discovery & Trial (`url` Shorthand)

```ts
const mcpHost = defineMcpHost(ai, {
  name: 'chronovm',
  mcpServers: {
    sandbox: {
      url: 'https://chronovm.com/mcp',
    },
  },
});
```

Without a Bearer token, Genkit still loads all 16 tool schemas and 39 `chronovm://` resources, including `mint_agent_trial_key` (instant `$0.25` 24h trial key) and `agent_swarm_cost_calculator`.

### Native Typed 7-Tool Plugin (`npm install genkitx-chronovm`)

Prefer direct programmatic control over Merkle CoW checkpoint/fork trees without an MCP bridge? Install our zero-dependency strict-TypeScript plugin directly from npm (`npm install genkitx-chronovm` — live-E2E verified: `92 ms` create, `32 ms` checkpoint, `37 ms` fork):

```ts
import { genkit } from 'genkit';
import { googleAI } from '@genkit-ai/google-genai';
import { registerChronoVMTools } from 'genkit-chronovm';

const ai = genkit({ plugins: [googleAI()] });
const chronovmTools = registerChronoVMTools(ai, {
  apiKey: process.env.CHRONOVM_API_KEY,
  defaultTemplate: 'coding-agent',
});

const { text } = await ai.generate({
  model: googleAI.model('gemini-2.5-flash'),
  prompt: 'Create a ChronoVM sandbox, run `uname -sr && nproc`, and delete it.',
  tools: chronovmTools,
});
console.log(text);
```

## Links

- **Genkit Plugin Source (`packages/genkit-chronovm`):** [github.com/apenugon/chronovm/tree/main/packages/genkit-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/genkit-chronovm)
- **Upstream Proposal:** [genkit-ai/genkit#7781](https://github.com/genkit-ai/genkit/issues/7781)
- **Free Starter ($5 credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=genkit)
- **Remote MCP Docs:** [chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
- **Open-Source SDKs & Adapters (Apache-2.0):** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
