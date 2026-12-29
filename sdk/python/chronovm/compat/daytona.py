"""1-line drop-in Daytona Sandbox shim for ChronoVM.

Replace ``from daytona import Daytona`` with
``from chronovm.compat.daytona import Daytona`` — no other code changes needed.
"""

from __future__ import annotations

from typing import Any, Dict, Optional

from chronovm.client import Sandbox as _ChronoVMBase, TurnResult


class _Process:
    """Daytona-compatible process handle."""

    def __init__(self, base: _ChronoVMBase) -> None:
        self._base = base

    def exec(self, command: str) -> "ProcessResult":
        result = self._base.turn(command)
        return ProcessResult(
            stdout=result.stdout,
            stderr="",
            exit_code=0 if result.ok else 1,
        )


class ProcessResult:
    """Daytona-compatible process result."""

    def __init__(self, stdout: str = "", stderr: str = "", exit_code: int = 0) -> None:
        self.stdout: str = stdout
        self.stderr: str = stderr
        self.exit_code: int = exit_code


class DaytonaSandbox:
    """Drop-in replacement for ``daytona.DaytonaSandbox`` backed by ChronoVM.

    Replace::

        from daytona import Daytona

    with::

        from chronovm.compat.daytona import Daytona
    """

    def __init__(self, base: _ChronoVMBase) -> None:
        self._base: _ChronoVMBase = base
        self.id: str = base.vm_id
        self.fork_ms: float = base.fork_ms
        self.process: _Process = _Process(base)

    def checkpoint(self, ckpt_id: Optional[str] = None) -> Dict[str, Any]:
        """ChronoVM extension: sub-ms Merkle RAM checkpoint."""
        return self._base.exit_snapshot()

    def delete(self) -> None:
        self._base.destroy()

    def __enter__(self) -> "DaytonaSandbox":
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        self.delete()

    def __repr__(self) -> str:
        return f"DaytonaSandbox(id={self.id!r})"


class Daytona:
    """Entry-point for the Daytona compat shim.

    Usage::

        from chronovm.compat.daytona import Daytona

        daytona = Daytona()
        sb = daytona.create()
    """

    def __init__(self, **kwargs: Any) -> None:
        self._kwargs = kwargs

    def create(self, params: Optional[Dict[str, Any]] = None) -> DaytonaSandbox:
        base = _ChronoVMBase.create(template="base")
        return DaytonaSandbox(base)

    def __repr__(self) -> str:
        return "Daytona()"