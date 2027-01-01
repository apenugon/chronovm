# `agentbox-provider-chronovm`

ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM community `CloudBackend` provider plugin for [AgentBox (`madarco/agentbox`)](https://github.com/madarco/agentbox).

- **Pause / resume with RAM+disk state at `$0.00/hr`:** `pause()` calls ChronoVM `/sleep`, `resume()` wakes warm microVMs in ~7 ms.
- **Hardware KVM isolation:** Dedicated Linux 6.12 kernel per box, live zero-reboot CPU/RAM scaling up to 32 vCPU / 64 GiB.
- **Free starter credit ($5, no card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=agentbox_chronovm
- **Zero-browser $0.25 agent trial key:** `POST https://chronovm.com/edge/v1/agent/trial`
