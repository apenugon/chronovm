# `genkitx-chronovm` — Bare-Metal Linux KVM MicroVM Tools for Google Genkit

Zero-dependency TypeScript plugin & 7-tool bundle for **[Google Genkit (`genkit-ai/genkit`)](https://github.com/genkit-ai/genkit)** powered by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 KVM microVMs.

- **Sub-10ms live Merkle CoW forks** (`base`, `coding-agent`, `desktop-agent`, `smp-4vcpu`, `debian-glibc`)
- **Full 7-tool Genkit toolkit**: `chronovm/createSandbox`, `chronovm/exec`, `chronovm/writeFile`, `chronovm/readFile`, `chronovm/checkpoint`, `chronovm/fork`, `chronovm/deleteSandbox`
- **Zero runtime dependencies** (standard ESM + `fetch` + strict TypeScript declarations)
- **Free `$5` Starter Key** via 1-click GitHub OAuth: [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=genkit_pkg)

## Quick Start

```ts
import { genkit } from "genkit";
import { googleAI } from "@genkit-ai/google-genai";
import { registerChronoVMTools, chronovmPlugin } from "genkitx-chronovm";

const ai = genkit({ plugins: [googleAI()] });
const chronovmTools = registerChronoVMTools(ai, {
  apiKey: process.env.CHRONOVM_API_KEY,
  defaultTemplate: "coding-agent",
});

const response = await ai.generate({
  model: googleAI.model("gemini-2.5-flash"),
  prompt: "Boot a ChronoVM sandbox, run `uname -sr && nproc`, and delete the sandbox.",
  tools: chronovmTools,
});
console.log(response.text);
```

## Verify Locally

```bash
npm run build
npm test
```

See the full **[Google Genkit + ChronoVM Integration Guide](https://chronovm.com/docs/genkit)** (also supports zero-code `@genkit-ai/mcp` via `https://chronovm.com/mcp`).
