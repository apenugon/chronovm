# Security Policy — `dsh-chronovm-sandbox`

## Reporting a Vulnerability

Please report security vulnerabilities privately to **security@chronovm.com** (or via GitHub Private Vulnerability Reporting on [`apenugon/chronovm`](https://github.com/apenugon/chronovm/security/advisories/new)). Do not open a public issue for undisclosed security bugs.

## Credential & Sandbox Hygiene

- Never hardcode `CHRONOVM_API_KEY` inside `cordis.patch.yml`, skills, or version-controlled files; always pass it via environment variables.
- Never bake API tokens or secrets into microVM checkpoints (`vm_checkpoint`); snapshot clean dependency layers first and inject per-run secrets afterward.
- Zero-signup trial keys minted via `mint_agent_trial_key` are ephemeral (24h TTL, IP-scoped) and should be treated as short-lived credentials.
- All execution happens inside hardware-isolated Linux 6.12 KVM microVMs on bare-metal AMD Zen 5 hosts with cloud metadata ranges (`169.254.169.254`) blocked at the egress firewall.
