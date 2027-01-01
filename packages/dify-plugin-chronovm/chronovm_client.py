"""ChronoVM microVM client using only stdlib urllib/json."""

from __future__ import annotations

import json
from typing import Any
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

DEFAULT_BASE_URL = "https://chronovm.com"
TIMEOUT = 30


class ChronoVMError(Exception):
    """An error with a user-safe message."""


def _request(
    method: str,
    url: str,
    api_key: str,
    body: dict[str, Any] | None = None,
    timeout: int = TIMEOUT,
) -> dict[str, Any]:
    """Make an HTTP request to ChronoVM API.

    Returns the parsed JSON response.
    Raises ChronoVMError on failure.
    """
    headers = {
        "Authorization": f"Bearer {api_key}",
        "Content-Type": "application/json",
        "Accept": "application/json",
    }

    data = json.dumps(body).encode("utf-8") if body is not None else None
    req = Request(url, data=data, headers=headers, method=method)

    try:
        with urlopen(req, timeout=timeout) as resp:
            response_body = resp.read().decode("utf-8")
            if not response_body:
                return {}
            return json.loads(response_body)
    except HTTPError as e:
        if e.code == 401:
            raise ChronoVMError("API key rejected. Check your chronovm_api_key.") from None
        if e.code == 429:
            raise ChronoVMError("Rate limit reached. Try again later.") from None

        error_body = ""
        try:
            error_body = e.read().decode("utf-8")
            error_data = json.loads(error_body)
            detail = error_data.get("error") or error_data.get("message") or ""
        except Exception:
            detail = ""

        raise ChronoVMError(
            detail if detail else f"ChronoVM API returned HTTP {e.code}."
        ) from None
    except URLError as e:
        raise ChronoVMError("Could not reach ChronoVM. Check network and base URL.") from None
    except json.JSONDecodeError as e:
        raise ChronoVMError("Invalid JSON from ChronoVM API.") from None


def create_sandbox(
    base_url: str,
    api_key: str,
    template: str | None = None,
    vcpus: int = 2,
    memory_mb: int = 2048,
) -> dict[str, Any]:
    """Create a new microVM sandbox.

    Returns dict with vm_id and other metadata.
    """
    body: dict[str, Any] = {"vcpus": vcpus, "mem_mib": memory_mb}
    if template:
        body["template"] = template

    url = f"{base_url.rstrip('/')}/edge/v1/sandboxes"
    return _request("POST", url, api_key, body)


def delete_sandbox(base_url: str, api_key: str, vm_id: str) -> dict[str, Any]:
    """Delete a microVM sandbox."""
    url = f"{base_url.rstrip('/')}/edge/v1/sandboxes/{vm_id}"
    return _request("DELETE", url, api_key)


def get_sandbox(base_url: str, api_key: str, vm_id: str) -> dict[str, Any]:
    """Get sandbox status and metadata."""
    url = f"{base_url.rstrip('/')}/edge/v1/sandboxes/{vm_id}"
    return _request("GET", url, api_key)


def exec_command(
    base_url: str, api_key: str, vm_id: str, command: str
) -> dict[str, Any]:
    """Execute a shell command in the sandbox.

    Returns dict with daemon.clean_stdout, daemon.stderr, daemon.exit_code.
    """
    url = f"{base_url.rstrip('/')}/edge/v1/sandboxes/{vm_id}/exec"
    return _request("POST", url, api_key, {"command": command})


def checkpoint_sandbox(
    base_url: str, api_key: str, vm_id: str, name: str | None = None
) -> dict[str, Any]:
    """Create a Merkle CoW checkpoint.

    Returns dict with checkpoint_id.
    """
    body: dict[str, Any] = {}
    if name:
        body["name"] = name

    url = f"{base_url.rstrip('/')}/edge/v1/sandboxes/{vm_id}/checkpoint"
    return _request("POST", url, api_key, body)


def sleep_sandbox(base_url: str, api_key: str, vm_id: str) -> dict[str, Any]:
    """Pause sandbox at $0/hr."""
    url = f"{base_url.rstrip('/')}/edge/v1/sandboxes/{vm_id}/sleep"
    return _request("POST", url, api_key, {})


def wake_sandbox(base_url: str, api_key: str, vm_id: str) -> dict[str, Any]:
    """Resume a sleeping sandbox."""
    url = f"{base_url.rstrip('/')}/edge/v1/sandboxes/{vm_id}/wake"
    return _request("POST", url, api_key, {})


def fork_sandbox(base_url: str, api_key: str, vm_id: str, checkpoint_id: str) -> dict[str, Any]:
    """Fork a new sandbox from a Merkle CoW checkpoint."""
    _ = vm_id
    body = {"template": checkpoint_id}
    url = f"{base_url.rstrip('/')}/edge/v1/sandboxes"
    return _request("POST", url, api_key, body)