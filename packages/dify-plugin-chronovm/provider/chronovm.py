"""ChronoVM provider credential validator."""

from __future__ import annotations

from typing import Any

from dify_plugin import ToolProvider
from dify_plugin.errors.tool import ToolProviderCredentialValidationError

from chronovm_client import ChronoVMError, _request


class ChronoVMProvider(ToolProvider):
    """ChronoVM API provider with key validation."""

    def _validate_credentials(self, credentials: dict[str, Any]) -> None:
        """Validate that the API key can reach ChronoVM.

        Makes one GET request to list sandboxes as a lightweight check.
        """
        api_key = credentials.get("chronovm_api_key", "")
        base_url = credentials.get("chronovm_base_url", "https://chronovm.com")

        try:
            url = f"{base_url.rstrip('/')}/edge/v1/sandboxes"
            _request("GET", url, api_key, timeout=15)
        except ChronoVMError as exc:
            raise ToolProviderCredentialValidationError(str(exc)) from exc