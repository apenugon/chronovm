# Copyright 2026 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""
ChronoVM backend adapter for OpenSandbox SandboxService.

Maps OpenSandbox lifecycle operations to ChronoVM Edge REST endpoints:
- create_sandbox → POST /edge/v1/sandboxes
- get_sandbox → GET /edge/v1/sandboxes/{id}
- list_sandboxes → GET /edge/v1/sandboxes
- exec_command → POST /edge/v1/sandboxes/{id}/exec
- pause_sandbox → POST /edge/v1/sandboxes/{id}/sleep
- resume_sandbox → POST /edge/v1/sandboxes/{id}/wake
- snapshot_sandbox → POST /edge/v1/sandboxes/{id}/checkpoint
- fork_sandbox → POST /edge/v1/sandboxes (template=checkpoint_id)
- delete_sandbox → DELETE /edge/v1/sandboxes/{id}
"""

from __future__ import annotations

import base64
import json
import os
import re
import shlex
import urllib.error
import urllib.request
from dataclasses import dataclass
from typing import Any, Dict, List, Optional, Tuple

_CMD_DONE_RE = re.compile(r"(?:\r?\n)?__CMD_DONE__:(-?\d+)\s*$")
_ENV_KEY_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")


class SandboxNotFoundError(Exception):
    """Raised when a sandbox ID is not found."""
    pass


class ChronoVMError(Exception):
    """Raised for ChronoVM API errors."""
    pass


@dataclass
class SandboxInfo:
    """Sandbox state information returned by ChronoVM."""
    id: str
    status: str
    template: Optional[str]
    vcpus: int
    memory_mb: int
    env: Dict[str, str]
    created_at: str
    timeout_secs: int


@dataclass
class ExecResult:
    """Result of a command execution."""
    exit_code: int
    stdout: str
    stderr: str


class ChronoVMBackend:
    """
    OpenSandbox SandboxService implementation backed by ChronoVM bare-metal KVM microVMs.
    
    Uses the ChronoVM Edge REST API to manage sandboxes via HTTPS.
    Zero runtime dependencies beyond Python stdlib.
    """
    
    def __init__(
        self,
        api_base: str = "https://chronovm.com",
        api_key: Optional[str] = None,
        timeout_secs: int = 60,
    ) -> None:
        """
        Initialize the ChronoVM backend.
        
        Args:
            api_base: Base URL for ChronoVM API (default: "https://chronovm.com")
            api_key: API key for authentication (defaults to CHRONOVM_API_KEY env var)
            timeout_secs: Request timeout in seconds
        """
        resolved_key = api_key if api_key is not None else os.environ.get("CHRONOVM_API_KEY", "")
        self.api_base = api_base.rstrip("/")
        self.api_key = resolved_key
        self.timeout_secs = timeout_secs
    
    def _request(
        self,
        method: str,
        path: str,
        data: Optional[Dict[str, Any]] = None,
    ) -> Tuple[int, Dict[str, Any]]:
        """
        Make an HTTP request to the ChronoVM API.
        
        Args:
            method: HTTP method (GET, POST, DELETE)
            path: API path (e.g., "/edge/v1/sandboxes")
            data: Optional JSON request body
            
        Returns:
            Tuple of (status_code, response_json)
            
        Raises:
            ChronoVMError: On non-JSON response or parse failure
        """
        url = f"{self.api_base}{path}"
        headers = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
        }
        
        body_bytes: Optional[bytes] = None
        if data is not None:
            body_bytes = json.dumps(data).encode("utf-8")
        
        req = urllib.request.Request(url, data=body_bytes, headers=headers, method=method)
        
        try:
            with urllib.request.urlopen(req, timeout=self.timeout_secs) as resp:
                status = resp.status
                resp_body = resp.read().decode("utf-8")
                
                if resp_body:
                    try:
                        json_resp = json.loads(resp_body)
                    except json.JSONDecodeError as e:
                        raise ChronoVMError(f"Invalid JSON response: {e}") from e
                else:
                    json_resp = {}
                
                return (status, json_resp)
                
        except urllib.error.HTTPError as e:
            resp_body = e.read().decode("utf-8")
            try:
                json_resp = json.loads(resp_body) if resp_body else {}
            except json.JSONDecodeError:
                json_resp = {"error": resp_body}
            
            return (e.code, json_resp)
        
        except urllib.error.URLError as e:
            raise ChronoVMError(f"Request failed: {e.reason}") from e
    
    def create_sandbox(
        self,
        template: Optional[str] = None,
        oci_image: Optional[str] = None,
        vcpus: int = 1,
        memory_mb: int = 512,
        env: Optional[Dict[str, str]] = None,
        timeout_secs: int = 3600,
    ) -> SandboxInfo:
        """
        Create a new sandbox.
        
        Args:
            template: Template name to instantiate
            oci_image: OCI image to use
            vcpus: Number of vCPUs (1-32)
            memory_mb: Memory in MB
            env: Environment variables to inject
            timeout_secs: Sandbox timeout in seconds
            
        Returns:
            SandboxInfo for the created sandbox
            
        Raises:
            ChronoVMError: If creation fails
            ValueError: If neither template nor oci_image provided
        """
        if template is None and oci_image is None:
            raise ValueError("Either template or oci_image must be provided")
        
        if vcpus < 1 or vcpus > 32:
            raise ValueError(f"vcpus must be 1-32, got {vcpus}")
        
        if memory_mb < 128:
            raise ValueError(f"memory_mb must be >= 128, got {memory_mb}")
        
        payload: Dict[str, Any] = {
            "vcpus": vcpus,
            "memory_mb": memory_mb,
            "timeout_secs": timeout_secs,
        }
        
        if template is not None:
            payload["template"] = template
        if oci_image is not None:
            payload["oci_image"] = oci_image
        if env is not None:
            payload["env"] = env
        
        status, resp = self._request("POST", "/edge/v1/sandboxes", payload)
        
        if status != 200 and status != 201:
            error_msg = resp.get("error", resp.get("message", str(resp)))
            raise ChronoVMError(f"Create sandbox failed ({status}): {error_msg}")
        
        return self._parse_sandbox_info(resp)
    
    def get_sandbox(self, sandbox_id: str) -> SandboxInfo:
        """
        Get sandbox information.
        
        Args:
            sandbox_id: Sandbox identifier
            
        Returns:
            SandboxInfo
            
        Raises:
            SandboxNotFoundError: If sandbox not found
            ChronoVMError: On other errors
        """
        status, resp = self._request("GET", f"/edge/v1/sandboxes/{sandbox_id}")
        
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        
        if status != 200:
            error_msg = resp.get("error", resp.get("message", str(resp)))
            raise ChronoVMError(f"Get sandbox failed ({status}): {error_msg}")
        
        return self._parse_sandbox_info(resp)
    
    def list_sandboxes(
        self,
        state: Optional[str] = None,
        limit: int = 100,
    ) -> List[SandboxInfo]:
        """
        List sandboxes.
        
        Args:
            state: Optional state filter (e.g., "running", "paused")
            limit: Max results to return
            
        Returns:
            List of SandboxInfo
        """
        path = f"/edge/v1/sandboxes?limit={limit}"
        if state:
            path += f"&state={state}"
        
        status, resp = self._request("GET", path)
        
        if status != 200:
            error_msg = resp.get("error", resp.get("message", str(resp)))
            raise ChronoVMError(f"List sandboxes failed ({status}): {error_msg}")
        
        sandboxes_data = resp.get("sandboxes", [])
        return [self._parse_sandbox_info(s) for s in sandboxes_data]
    
    def exec_command(
        self,
        sandbox_id: str,
        command: str,
        args: Optional[List[str]] = None,
        env: Optional[Dict[str, str]] = None,
        timeout_secs: int = 300,
    ) -> ExecResult:
        """
        Execute a command in the sandbox.
        
        Args:
            sandbox_id: Sandbox identifier
            command: Command to execute
            args: Optional command arguments
            env: Optional environment variables (secret-safe injection)
            timeout_secs: Command timeout
            
        Returns:
            ExecResult with exit_code, stdout, stderr
            
        Raises:
            SandboxNotFoundError: If sandbox not found
            ChronoVMError: On execution failure
        """
        full_command = command
        if args:
            full_command = " ".join([command] + args)
        
        if env:
            # Secret-safe env injection: validate keys and export via base64-wrapped script
            exports: List[str] = []
            for k, v in env.items():
                if not _ENV_KEY_RE.match(k):
                    raise ValueError(f"Invalid environment variable name: {k!r}")
                exports.append(f"export {k}={shlex.quote(v)}")
            wrapped = "\n".join(exports + [full_command])
            b64 = base64.b64encode(wrapped.encode("utf-8")).decode("ascii")
            cmd_to_send = f"sh -c \"$(printf %s {b64} | base64 -d)\""
        else:
            cmd_to_send = full_command
        
        payload: Dict[str, Any] = {
            "command": cmd_to_send,
            "timeout_secs": timeout_secs,
        }
        
        if env is not None:
            payload["env"] = env
        
        status, resp = self._request(
            "POST",
            f"/edge/v1/sandboxes/{sandbox_id}/exec",
            payload,
        )
        
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        
        if status != 200:
            error_msg = resp.get("error", resp.get("message", "exec request failed"))
            raise ChronoVMError(f"Exec failed ({status}): {error_msg}")
        
        daemon = resp.get("daemon")
        daemon_dict: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        raw_stdout = str(
            resp.get("stdout")
            if resp.get("stdout") is not None
            else daemon_dict.get("stdout")
            if daemon_dict.get("stdout") is not None
            else daemon_dict.get("output", "")
        )
        raw_stderr = str(
            resp.get("stderr")
            if resp.get("stderr") is not None
            else daemon_dict.get("stderr", "")
        )
        exit_code_val = (
            resp.get("exit_code")
            if resp.get("exit_code") is not None
            else daemon_dict.get("exit_code")
        )
        match = _CMD_DONE_RE.search(raw_stdout)
        if match:
            if exit_code_val is None:
                exit_code_val = int(match.group(1))
            raw_stdout = raw_stdout[: match.start()]
        return ExecResult(
            exit_code=int(exit_code_val) if exit_code_val is not None else 0,
            stdout=raw_stdout,
            stderr=raw_stderr,
        )
    
    def pause_sandbox(self, sandbox_id: str) -> None:
        """
        Pause sandbox (sleep state).
        
        Args:
            sandbox_id: Sandbox identifier
            
        Raises:
            SandboxNotFoundError: If sandbox not found
            ChronoVMError: On failure
        """
        status, resp = self._request(
            "POST",
            f"/edge/v1/sandboxes/{sandbox_id}/sleep",
            {},
        )
        
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        
        if status != 200 and status != 204:
            error_msg = resp.get("error", resp.get("message", str(resp)))
            raise ChronoVMError(f"Pause failed ({status}): {error_msg}")
    
    def resume_sandbox(self, sandbox_id: str) -> None:
        """
        Resume sandbox (wake state).
        
        Args:
            sandbox_id: Sandbox identifier
            
        Raises:
            SandboxNotFoundError: If sandbox not found
            ChronoVMError: On failure
        """
        status, resp = self._request(
            "POST",
            f"/edge/v1/sandboxes/{sandbox_id}/wake",
            {},
        )
        
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        
        if status != 200 and status != 204:
            error_msg = resp.get("error", resp.get("message", str(resp)))
            raise ChronoVMError(f"Resume failed ({status}): {error_msg}")
    
    def snapshot_sandbox(self, sandbox_id: str) -> str:
        """
        Create a checkpoint snapshot of the sandbox.
        
        Args:
            sandbox_id: Sandbox identifier
            
        Returns:
            Checkpoint ID (can be used with fork_sandbox or template=)
            
        Raises:
            SandboxNotFoundError: If sandbox not found
            ChronoVMError: On failure
        """
        status, resp = self._request(
            "POST",
            f"/edge/v1/sandboxes/{sandbox_id}/checkpoint",
            {},
        )
        
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        
        if status != 200 and status != 201:
            error_msg = resp.get("error", resp.get("message", str(resp)))
            raise ChronoVMError(f"Snapshot failed ({status}): {error_msg}")
        
        daemon = resp.get("daemon")
        daemon_dict: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        checkpoint_id = (
            resp.get("checkpoint_id")
            or resp.get("ckpt_id")
            or daemon_dict.get("checkpoint_id")
            or daemon_dict.get("ckpt_id")
            or resp.get("id")
        )
        if checkpoint_id is None:
            raise ChronoVMError(f"Checkpoint response missing checkpoint_id: {resp}")
        
        return str(checkpoint_id)
    
    def fork_sandbox(
        self,
        checkpoint_id: str,
        vcpus: int = 1,
        memory_mb: int = 512,
    ) -> SandboxInfo:
        """
        Fork a sandbox from a checkpoint.
        
        Args:
            checkpoint_id: Checkpoint ID from snapshot_sandbox
            vcpus: Number of vCPUs (1-32)
            memory_mb: Memory in MB
            
        Returns:
            SandboxInfo for the forked sandbox
            
        Raises:
            ChronoVMError: On failure
            ValueError: If vcpus or memory_mb are out of range
        """
        if vcpus < 1 or vcpus > 32:
            raise ValueError(f"vcpus must be 1-32, got {vcpus}")
        
        if memory_mb < 128:
            raise ValueError(f"memory_mb must be >= 128, got {memory_mb}")
        
        payload: Dict[str, Any] = {
            "template": checkpoint_id,
            "vcpus": vcpus,
            "memory_mb": memory_mb,
        }
        
        status, resp = self._request("POST", "/edge/v1/sandboxes", payload)
        
        if status != 200 and status != 201:
            error_msg = resp.get("error", resp.get("message", str(resp)))
            raise ChronoVMError(f"Fork failed ({status}): {error_msg}")
        
        return self._parse_sandbox_info(resp)
    
    def delete_sandbox(self, sandbox_id: str) -> None:
        """
        Delete a sandbox (idempotent).
        
        Args:
            sandbox_id: Sandbox identifier
            
        Raises:
            ChronoVMError: On failure (excluding 404)
        """
        status, resp = self._request("DELETE", f"/edge/v1/sandboxes/{sandbox_id}")
        
        # 404 is OK (already deleted, idempotent)
        if status == 404:
            return
        
        if status != 200 and status != 204:
            error_msg = resp.get("error", resp.get("message", str(resp)))
            raise ChronoVMError(f"Delete failed ({status}): {error_msg}")
    
    def _parse_sandbox_info(self, resp: Dict[str, Any]) -> SandboxInfo:
        """
        Parse sandbox info from API response.
        
        Args:
            resp: JSON response data
            
        Returns:
            SandboxInfo
            
        Raises:
            ChronoVMError: If required fields are missing
        """
        daemon = resp.get("daemon")
        daemon_dict: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        sandbox_id = (
            resp.get("id")
            or resp.get("vm_id")
            or resp.get("sandbox_id")
            or daemon_dict.get("vm_id")
            or daemon_dict.get("id")
        )
        if sandbox_id is None:
            raise ChronoVMError(f"Response missing 'id'/'vm_id': {resp}")
        
        default_status = "running" if resp.get("ok") is True else "unknown"
        return SandboxInfo(
            id=str(sandbox_id),
            status=str(resp.get("status") or daemon_dict.get("status") or default_status),
            template=resp.get("template") or daemon_dict.get("template"),
            vcpus=int(resp.get("vcpus") or daemon_dict.get("vcpus") or 1),
            memory_mb=int(resp.get("memory_mb") or daemon_dict.get("memory_mb") or 512),
            env=resp.get("env", {}),
            created_at=str(resp.get("created_at", "")),
            timeout_secs=int(resp.get("timeout_secs", 3600)),
        )