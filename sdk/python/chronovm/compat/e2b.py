"""1-line drop-in E2B Sandbox shim for ChronoVM.

Replace ``from e2b_code_interpreter import Sandbox`` with
``from chronovm.compat.e2b import Sandbox`` — no other code changes needed.

Talks to the ChronoVM Control Plane at :8820.
"""

from __future__ import annotations

from typing import Any, Dict, List, Optional

from chronovm.client import Sandbox as _ChronoVMBase, TurnResult, ChronoVMError


class _Commands:
    """E2B-compatible ``sb.commands`` namespace."""

    def __init__(self, sb: _E2BSandbox) -> None:
        self._sb = sb

    def run(self, cmd: str, *, timeout_ms: Optional[int] = None,
            envs: Optional[Dict[str, str]] = None,
            cwd: Optional[str] = None) -> "CommandResult":
        result: TurnResult = self._sb._base.turn(cmd)
        return CommandResult(
            stdout=result.stdout,
            stderr="",
            exit_code=0 if result.ok else 1,
        )


class CommandResult:
    """E2B-compatible CommandResult."""

    def __init__(self, stdout: str = "", stderr: str = "", exit_code: int = 0) -> None:
        self.stdout: str = stdout
        self.stderr: str = stderr
        self.exit_code: int = exit_code

    def __repr__(self) -> str:
        return f"CommandResult(exit_code={self.exit_code}, stdout={self.stdout!r})"


class _E2BSandbox:
    """Drop-in replacement for ``e2b_code_interpreter.Sandbox`` backed by ChronoVM.

    Replace::

        from e2b_code_interpreter import Sandbox

    with::

        from chronovm.compat.e2b import Sandbox
    """

    def __init__(self, base: _ChronoVMBase) -> None:
        self._base: _ChronoVMBase = base
        self.sandbox_id: str = base.vm_id
        self.client_id: str = base.vm_id
        self.commands: _Commands = _Commands(self)
        self.fork_ms: float = base.fork_ms

    @classmethod
    def create(
        cls,
        *,
        template: Optional[str] = None,
        envs: Optional[Dict[str, str]] = None,
        metadata: Optional[Dict[str, str]] = None,
        timeout_ms: Optional[int] = None,
    ) -> "_E2BSandbox":
        base = _ChronoVMBase.create(template=template or "base")
        return cls(base)

    def kill(self) -> None:
        self._base.destroy()

    def __enter__(self) -> "_E2BSandbox":
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        self.kill()

    def __repr__(self) -> str:
        return f"Sandbox(sandbox_id={self.sandbox_id!r})"


# Public alias — the one-line drop-in
Sandbox = _E2BSandbox