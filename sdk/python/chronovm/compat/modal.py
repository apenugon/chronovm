"""1-line drop-in Modal Sandbox shim for ChronoVM.

Replace ``import modal`` + ``modal.Sandbox.create()`` with
``from chronovm.compat.modal import Sandbox`` — no other code changes needed.
"""

from __future__ import annotations

from typing import Any, Dict, Optional

from chronovm.client import Sandbox as _ChronoVMBase, TurnResult


class _ExecHandle:
    """Modal-compatible exec handle."""

    def __init__(self, result: TurnResult) -> None:
        self._result = result
        self.stdout: str = result.stdout
        self.returncode: int = 0 if result.ok else 1

    def wait(self) -> int:
        return self.returncode

    @property
    def exit_code(self) -> int:
        return self.returncode


class Sandbox:
    """Drop-in replacement for ``modal.Sandbox`` backed by ChronoVM.

    Replace::

        import modal
        sb = modal.Sandbox.create()

    with::

        from chronovm.compat.modal import Sandbox
        sb = Sandbox.create()
    """

    def __init__(self, base: _ChronoVMBase) -> None:
        self._base: _ChronoVMBase = base
        self.object_id: str = base.vm_id
        self.fork_ms: float = base.fork_ms

    @classmethod
    def create(cls, *args: Any, **kwargs: Any) -> "Sandbox":
        base = _ChronoVMBase.create(template=str(kwargs.get("template", "base")))
        return cls(base)

    def exec(self, *cmd_parts: str, **kwargs: Any) -> _ExecHandle:
        cmd: str = " ".join(cmd_parts)
        result = self._base.turn(cmd)
        return _ExecHandle(result)

    def snapshot_memory(self) -> Dict[str, Any]:
        """ChronoVM extension: sub-ms Merkle RAM snapshot."""
        return self._base.exit_snapshot()

    def terminate(self) -> None:
        self._base.destroy()

    def __enter__(self) -> "Sandbox":
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        self.terminate()

    def __repr__(self) -> str:
        return f"Sandbox(object_id={self.object_id!r})"