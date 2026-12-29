"""ChronoVM Agent Swarm Example: 2 ms Live Fork, 3-Way Merkle Merge, Live Scaling & $0/hr Sleep."""
from __future__ import annotations

import os
from chronovm import ChronoVM


def main() -> None:
    cvm = ChronoVM(
        base_url=os.environ.get("CHRONOVM_URL", "https://chronovm.com"),
        api_key=os.environ["CHRONOVM_API_KEY"],
    )

    # 1. Fork a 4-vCPU / 8 GiB live Linux 6.12 sandbox in ~2.75 ms
    base = cvm.create_sandbox(template="smp-4vcpu", vcpus=4, mem_mib=8192)
    try:
        # 2. Mint a spend-capped ($2.00 hard cap) revocable worker token so a runaway agent cannot burn your LLM bill
        tok = cvm.create_proxy_token(
            label="swarm-worker-a",
            spend_cap_usd=2.0,
            allowed_models="claude-sonnet-4,gpt-5",
            vm_id=base.vm_id,
        )
        print("Worker proxy token minted:", tok.get("token_id"))

        # 3. Run a 2-worker parallel coding swarm with host-side 3-way Merkle merge (~50 ms)
        swarm = cvm.swarm_run(
            base_vm=base.vm_id,
            mode="merge",
            tasks=[
                {"name": "auth-fix", "cmd": "mkdir -p /workspace/src && echo 'def auth(): return True' > /workspace/src/auth.py"},
                {"name": "unit-tests", "cmd": "mkdir -p /workspace/tests && echo 'assert True' > /workspace/tests/test_auth.py"},
            ],
            auto_commit=True,
        )
        print("Swarm 3-way merge:", swarm)

        # 4. Dynamically shrink CPU & RAM live with zero reboot (reclaims physical host RAM via virtio-balloon MADV_DONTNEED)
        shrunk = base.scale(vcpus=1, mem_mib=2048, net_mbps=50)
        print("Live scaled down (zero reboot):", shrunk)

        # 5. Freeze at $0.00/hr while waiting for human approval or LLM turns, then wake in ~2 ms
        base.sleep()
        base.wake()
    finally:
        base.stop()


if __name__ == "__main__":
    main()
