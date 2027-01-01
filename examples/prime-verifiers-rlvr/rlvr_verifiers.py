#!/usr/bin/env python3
"""Prime Intellect `verifiers` v1 × ChronoVM parallel CoW-fork RLVR rollout example.

Demonstrates booting one seed Linux 6.12 KVM microVM via `verifiers` v1's
`CustomRuntimeConfig`, taking a live full-state Merkle CoW `Snapshot`, and
fanning out N isolated parallel rollout branches concurrently.
"""

from __future__ import annotations

import asyncio
import os
import statistics
import time
from typing import Any


async def run_parallel_rlvr_rollouts(num_rollouts: int = 8) -> None:
    """Boot a seed environment, snapshot it, and fork N parallel rollouts."""
    if not os.environ.get("CHRONOVM_API_KEY"):
        raise SystemExit(
            "Set CHRONOVM_API_KEY (free $5 starter key: https://chronovm.com/studio?tab=billing&mode=register)"
        )

    from verifiers.v1.configs.runtime import CustomRuntimeConfig  # type: ignore[import-not-found]
    from verifiers.v1.runtimes import backend_cls, provision_backend  # type: ignore[import-not-found]

    cfg: Any = CustomRuntimeConfig.model_validate(
        {
            "type": "custom",
            "import_path": "chronovm.adapters.prime_verifiers.ChronoVMBackend",
            "region": os.environ.get("CHRONOVM_REGION", "us-east-1"),
            "vcpus": 4,
            "memory_mb": 4096,
        }
    )
    cls: Any = backend_cls(cfg)

    t0 = time.perf_counter()
    async with provision_backend(cfg, name="rlvr-seed") as parent:
        boot_ms = (time.perf_counter() - t0) * 1000.0
        rt = parent.bind()
        await rt.write("/workspace/env_state.txt", b"prime-rlvr-base-v1")

        t_snap = time.perf_counter()
        snap = await parent.snapshot()
        snap_ms = (time.perf_counter() - t_snap) * 1000.0
        await parent.wait_snapshot(snap)
        await cls.wait_restorable(snap)

        fork_cfg = cls.restore_config(cfg, snap)

        async def _rollout(idx: int) -> float:
            tf0 = time.perf_counter()
            async with provision_backend(fork_cfg, name=f"rlvr-branch-{idx}") as child:
                fork_ms = (time.perf_counter() - tf0) * 1000.0
                crt = child.bind()
                res = await crt.run(
                    [
                        "sh",
                        "-c",
                        (
                            f"base=$(cat /workspace/env_state.txt); "
                            f"printf 'branch-{idx}' > /workspace/rollout.txt; "
                            f"echo \"$base|$(cat /workspace/rollout.txt)|$(nproc)\""
                        ),
                    ],
                    {},
                )
                if res.exit_code != 0 or f"prime-rlvr-base-v1|branch-{idx}|" not in res.stdout:
                    raise RuntimeError(f"Rollout {idx} failed: {res}")
                return fork_ms

        t_wall = time.perf_counter()
        fork_times = await asyncio.gather(*(_rollout(i) for i in range(num_rollouts)))
        wall_ms = (time.perf_counter() - t_wall) * 1000.0

    await parent.verify_stopped()
    print(
        f"ChronoVM × Prime verifiers v1 PASS: boot={boot_ms:.1f}ms "
        f"snapshot={snap_ms:.1f}ms fork_min={min(fork_times):.1f}ms "
        f"fork_med={statistics.median(fork_times):.1f}ms "
        f"total_{num_rollouts}x_wall={wall_ms:.1f}ms"
    )


if __name__ == "__main__":
    asyncio.run(run_parallel_rlvr_rollouts())
