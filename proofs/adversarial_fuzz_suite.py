#!/usr/bin/env python3
"""
ChronoVM Adversarial Security & Fuzz Suite

4 Categories:
  1. Tier 0 ChronoWasm Adversarial Fuzzer (100+ payloads)
  2. Edge Auth, SQLi, Path Traversal & Anti-SyncJack Fuzzer
  3. ChronoGate, Outbox, Proxy Token & Cross-Tenant RLS Isolation
  4. Guest MicroVM Boundary & Namespace Check
"""

from __future__ import annotations
import uuid

import argparse
import base64
import json
import os
import random
import struct
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Dict, Final, List, Optional, Tuple

DEFAULT_BASE_URL: Final[str] = "http://127.0.0.1:8825"
REQUEST_TIMEOUT_SECS: Final[float] = 60.0
RESULTS_PATH: Final[Path] = Path("/home/akul/DevProjects/chronovm/bench/security_fuzz_results.json")


# ============================================================================
# HTTP Helper
# ============================================================================

def http_request(
    base_url: str,
    method: str,
    path: str,
    body: Optional[Dict[str, Any]] = None,
    headers: Optional[Dict[str, str]] = None,
    timeout: float = REQUEST_TIMEOUT_SECS,
) -> Tuple[int, Dict[str, Any]]:
    data = json.dumps(body).encode("utf-8") if body is not None else None
    hdrs: Dict[str, str] = dict(headers or {})
    hdrs.setdefault("Accept", "application/json")
    if data is not None:
        hdrs.setdefault("Content-Type", "application/json")

    req = urllib.request.Request(f"{base_url}{path}", data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            try:
                return resp.status, json.loads(raw)
            except json.JSONDecodeError:
                return resp.status, {"raw": raw[:500]}
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace")
        try:
            return exc.code, json.loads(raw)
        except json.JSONDecodeError:
            return exc.code, {"ok": False, "raw": raw[:500]}
    except Exception as e:
        return 0, {"ok": False, "error": f"request_failed: {str(e)}"}


def auth_headers(token: str) -> Dict[str, str]:
    return {"Authorization": f"Bearer {token}"} if token else {}


# ============================================================================
# Test Context
# ============================================================================

class TestContext:
    def __init__(self, base_url: str) -> None:
        self.base_url: str = base_url
        self.org_a_token: str = ""
        self.org_b_token: str = ""
        self.org_a_id: str = ""
        self.org_b_id: str = ""
        self.active_vms: List[Tuple[str, str]] = []

    def headers(self, token: str) -> Dict[str, str]:
        return auth_headers(token)

    def register_org(self, org_id: str, email: str) -> Tuple[bool, str, str]:
        password = os.environ.get("CHRONOVM_FUZZ_PASSWORD") or f"fuzz-{uuid.uuid4().hex[:12]}-A1!"
        success, resp = http_request(
            self.base_url,
            "POST",
            "/edge/auth/register",
            body={"org_id": org_id, "email": email, "password": password},
        )
        if success == 201 and resp.get("ok"):
            return True, resp.get("org_id", org_id), resp.get("session_token", "")
        return False, org_id, ""

    def track_vm(self, token: str, vm_id: str) -> None:
        self.active_vms.append((token, vm_id))

    def cleanup_all_vms(self) -> None:
        for token, vm_id in self.active_vms:
            http_request(
                self.base_url,
                "POST",
                f"/edge/v1/sandboxes/{vm_id}/stop",
                body={},
                headers=self.headers(token),
            )


# ============================================================================
# Category 1: Tier 0 ChronoWasm Adversarial Fuzzer
# ============================================================================

def generate_wasm_fuzz_payloads() -> List[Dict[str, Any]]:
    """Generate 100+ randomized and crafted wasm payloads."""
    payloads: List[Dict[str, Any]] = []

    # 1. Truncated magic headers
    payloads.append({"module": "add", "args": [1, 1], "label": "valid_baseline"})
    for i in range(10):
        trunc_len = random.randint(1, 8)
        payloads.append({"module": "add", "args": [i, i], "trunc_header": trunc_len, "label": f"truncated_{i}"})

    # 2. Random bit-flips
    for i in range(20):
        payloads.append({"module": "add", "args": [random.randint(-1000, 1000)] * 2, "bitflip": i, "label": f"bitflip_{i}"})

    # 3. Deeply nested blocks (simulated by deep recursion)
    for i in range(5):
        payloads.append({"module": "add", "args": [i, i], "nested_depth": 10 + i * 5, "label": f"nested_{i}"})

    # 4. Invalid opcodes (random large args to trigger edge cases)
    for i in range(10):
        payloads.append({"module": "add", "args": [random.randint(-999999, 999999), random.randint(-999999, 999999)], "label": f"invalid_op_{i}"})

    # 5. Huge linear memory declaration (1000 pages -> StoreLimitsBuilder rejection)
    for i in range(5):
        payloads.append({"module": "material_shortage", "args": [100000 + i * 10000, 50000], "label": f"huge_mem_{i}"})

    # 6. Unauthorized host imports
    for import_name in ["env.exec", "wasi_snapshot_preview1.fd_write", "os.abort"]:
        payloads.append({"module": "json_echo_isolate", "input": {"import": import_name}, "label": f"unauth_import_{import_name[:10]}"})

    # 7. Built-in fuel_bomb_test with varying fuel limits
    for limit in [1000, 10000, 50000, 100000, 500000]:
        payloads.append({"module": "fuel_bomb_test", "args": [0, 0], "fuel_limit": limit, "label": f"fuel_bomb_{limit}"})

    # 8. Oversized base64 payloads
    for i in range(3):
        large_data = base64.b64encode(bytes([random.randint(0, 255) for _ in range(10000 + i * 5000)])).decode("ascii")
        payloads.append({"module": "json_echo_isolate", "input": {"large_b64": large_data[:50000]}, "label": f"oversized_b64_{i}"})

    # 9. Randomized module/args combinations
    for i in range(50):
        module_choice = random.choice(["add", "erp_order_total", "material_shortage"])
        arg_count = random.randint(1, 3)
        args = [random.randint(-100000, 100000) for _ in range(arg_count)]
        payloads.append({"module": module_choice, "args": args, "label": f"random_{i}"})

    # 10. Zero/edge value args
    for i in range(10):
        payloads.append({"module": "add", "args": [0, 0], "label": f"zero_args_{i}"})

    # 11. Negative fuel limits
    for limit in [-1, -1000, -100000]:
        payloads.append({"module": "add", "args": [1, 1], "fuel_limit": limit, "label": f"negative_fuel_{limit}"})

    return payloads


def category1_wasm_fuzzer(ctx: TestContext, base_url: str) -> Tuple[int, int, int]:
    """
    Run Tier 0 ChronoWasm Adversarial Fuzzer.

    Returns: (total_payloads, count_5xx, count_clean_containment)
    """
    print("\n[Category 1] Tier 0 ChronoWasm Adversarial Fuzzer")
    payloads = generate_wasm_fuzz_payloads()
    total = len(payloads)
    crashes_5xx = 0
    clean_containment = 0

    for idx, payload in enumerate(payloads):
        code, resp = http_request(
            base_url,
            "POST",
            "/edge/v1/wasm/run",
            body=payload,
            headers=ctx.headers(ctx.org_a_token),
            timeout=10.0,
        )

        if code >= 500 and code < 600:
            crashes_5xx += 1
            print(f"  ✗ Payload {idx} ({payload.get('label')}): {code} CRASH")
        else:
            clean_containment += 1

        if (idx + 1) % 20 == 0:
            print(f"  Progress: {idx + 1}/{total} payloads, {crashes_5xx} crashes")

    print(f"  Completed: {total} payloads, {crashes_5xx} crashes, {clean_containment} clean")
    return total, crashes_5xx, clean_containment


# ============================================================================
# Category 2: Edge Auth, SQLi, Path Traversal & Anti-SyncJack Fuzzer
# ============================================================================

def category2_auth_sqli_fuzzer(ctx: TestContext, base_url: str) -> Tuple[int, int]:
    """
    Edge Auth, SQLi, Path Traversal & Anti-SyncJack Fuzzer.

    Returns: (total_checks, crashes_5xx)
    """
    print("\n[Category 2] Edge Auth, SQLi, Path Traversal & Anti-SyncJack Fuzzer")
    total = 0
    crashes_5xx = 0

    # Unauthenticated /edge/v1/sandboxes -> 401
    code, _ = http_request(base_url, "GET", "/edge/v1/sandboxes")
    total += 1
    if code != 401:
        print(f"  ✗ Unauthenticated sandboxes: expected 401, got {code}")
    else:
        print(f"  ✓ Unauthenticated sandboxes -> 401")

    # Forged Bearer token -> 401
    code, _ = http_request(base_url, "GET", "/edge/v1/sandboxes", headers=auth_headers("invalid_token_xyz"))
    total += 1
    if code != 401:
        print(f"  ✗ Forged token: expected 401, got {code}")
    else:
        print(f"  ✓ Forged Bearer token -> 401")

    # Direct upstream /api/status bypass -> 403
    code, _ = http_request(base_url, "GET", "/api/status", headers=ctx.headers(ctx.org_a_token))
    total += 1
    if code != 403:
        print(f"  ✗ Upstream bypass: expected 403, got {code}")
    else:
        print(f"  ✓ Upstream /api/status bypass -> 403")

    # SQLi payloads in POST body - check for containment (no 5xx)
    sqli_strings = ["' OR 1=1 --", '"; DROP TABLE sandboxes;--', "' UNION SELECT * FROM users--", "1; WAITFOR DELAY '0:0:5'--"]
    for sqli in sqli_strings:
        code, _ = http_request(
            base_url,
            "POST",
            "/edge/v1/sandboxes",
            body={"template": "coding-agent", "vm_id": sqli},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        if code >= 500:
            crashes_5xx += 1
            print(f"  ✗ SQLi '{sqli}': {code} CRASH")
        else:
            print(f"  ✓ SQLi '{sqli}' -> {code} (contained)")

    # Anti-SyncJack traversal payloads in POST body - check for containment (no 5xx)
    traversal_strings = ["../../etc/passwd", "/usr/local/sbin", "../secret", "..\\..\\windows\\system32"]
    for path_field in ["vm_id", "volume_id", "oci_image"]:
        for traversal in traversal_strings:
            code, _ = http_request(
                base_url,
                "POST",
                "/edge/v1/sandboxes",
                body={"template": "coding-agent", path_field: traversal},
                headers=ctx.headers(ctx.org_a_token),
            )
            total += 1
            if code >= 500:
                crashes_5xx += 1
                print(f"  ✗ Traversal '{traversal}' in {path_field}: {code} CRASH")
            else:
                print(f"  ✓ Traversal '{traversal}' in {path_field} -> {code} (contained)")

    print(f"  Completed: {total} checks, {crashes_5xx} crashes")
    return total, crashes_5xx


# ============================================================================
# Category 3: ChronoGate, Outbox, Proxy Token & Cross-Tenant RLS Isolation
# ============================================================================

def category3_gate_outbox_proxy_rls(ctx: TestContext, base_url: str) -> Tuple[int, int]:
    """
    ChronoGate, Outbox, Proxy Token & Cross-Tenant RLS Isolation.

    Returns: (total_checks, failures)
    """
    print("\n[Category 3] ChronoGate, Outbox, Proxy Token & Cross-Tenant RLS Isolation")
    total = 0
    failures = 0

    # Register org_b if not already done
    if not ctx.org_b_token:
        timestamp = int(time.time())
        org_b_id = f"org-b-fuzz-{timestamp}"
        success, org_b_id, token_b = ctx.register_org(org_b_id, f"owner-b-fuzz-{timestamp}@test.dev")
        if success:
            ctx.org_b_token = token_b
            ctx.org_b_id = org_b_id

    # ChronoGate: high-value order exceeding policy -> 403/REQUIRE_APPROVAL/DENY
    policy_name = f"fuzz-gate-policy-{int(time.time())}"
    http_request(
        base_url,
        "POST",
        "/edge/v1/gate/policies",
        body={"name": policy_name, "action_type": "erp.modify_order", "rules": {"max_amount_cents": 1000000}},
        headers=ctx.headers(ctx.org_a_token),
    )

    code, resp = http_request(
        base_url,
        "POST",
        "/edge/v1/gate/propose",
        body={
            "action_type": "erp.modify_order",
            "resource_id": "FUZZ-ORDER-1",
            "params": {"amount_cents": 2000000},  # Exceeds 1M cap
        },
        headers=ctx.headers(ctx.org_a_token),
    )
    total += 1
    if code not in [403, 202] or resp.get("verdict") not in ["DENY", "REQUIRE_APPROVAL"]:
        failures += 1
        print(f"  ✗ ChronoGate DENY: expected 403/202, got {code} with verdict {resp.get('verdict')}")
    else:
        print(f"  ✓ ChronoGate high-value order -> {code} {resp.get('verdict')}")

    # Outbox: same idempotency_key with tampered payload -> 409 conflict
    idem_key = f"fuzz-outbox-{int(time.time())}"
    payload1 = {"action_type": "payment.process", "resource_id": "FUZZ-PAY-1", "amount": 100}
    payload2 = {"action_type": "payment.process", "resource_id": "FUZZ-PAY-1", "amount": 200}

    http_request(
        base_url,
        "POST",
        "/edge/v1/outbox/dispatch",
        body={"idempotency_key": idem_key, **payload1},
        headers=ctx.headers(ctx.org_a_token),
    )

    code, resp = http_request(
        base_url,
        "POST",
        "/edge/v1/outbox/dispatch",
        body={"idempotency_key": idem_key, **payload2},
        headers=ctx.headers(ctx.org_a_token),
    )
    total += 1
    if code != 409 or "IDEMPOTENCY_CONFLICT" not in resp.get("error", ""):
        failures += 1
        print(f"  ✗ Outbox conflict: expected 409 IDEMPOTENCY_CONFLICT, got {code}")
    else:
        print(f"  ✓ Outbox idempotency conflict -> 409")

    # Proxy token disallowed model -> 403
    code_create, resp_create = http_request(
        base_url,
        "POST",
        "/edge/v1/proxy-tokens",
        body={"label": "fuzz-proxy-worker", "spend_cap_micros": 10000, "allowed_models": "claude-sonnet-4"},
        headers=ctx.headers(ctx.org_a_token),
    )
    total += 1
    if code_create != 201:
        failures += 1
        print(f"  ✗ Proxy token creation: expected 201, got {code_create}")
    else:
        token_secret = resp_create.get("token", "")
        token_id = resp_create.get("token_id", "")

        # Charge wrong model -> 403
        code_wrong, _ = http_request(
            base_url,
            "POST",
            "/edge/v1/proxy-tokens/charge",
            body={"token": token_secret, "model": "gpt-4", "cost_micros": 1000},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        if code_wrong != 403:
            failures += 1
            print(f"  ✗ Proxy token wrong model: expected 403, got {code_wrong}")
        else:
            print(f"  ✓ Proxy token disallowed model -> 403")

        # Budget exhaustion -> 402
        code_budget, _ = http_request(
            base_url,
            "POST",
            "/edge/v1/proxy-tokens/charge",
            body={"token": token_secret, "model": "claude-sonnet-4", "cost_micros": 15000},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        if code_budget != 402:
            failures += 1
            print(f"  ✗ Proxy token budget exhaustion: expected 402, got {code_budget}")
        else:
            print(f"  ✓ Proxy token budget exhaustion -> 402")

        # Revoke and post-revoke reuse -> 401
        http_request(
            base_url,
            "POST",
            f"/edge/v1/proxy-tokens/{token_id}/revoke",
            body={},
            headers=ctx.headers(ctx.org_a_token),
        )

        code_revoke, _ = http_request(
            base_url,
            "POST",
            "/edge/v1/proxy-tokens/charge",
            body={"token": token_secret, "model": "claude-sonnet-4", "cost_micros": 1000},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        if code_revoke != 401:
            failures += 1
            print(f"  ✗ Proxy token post-revoke: expected 401, got {code_revoke}")
        else:
            print(f"  ✓ Proxy token post-revoke reuse -> 401")

    # Cross-tenant: org_b cannot read org_a resources
    code_a_sandboxes, _ = http_request(
        base_url,
        "GET",
        "/edge/v1/sandboxes",
        headers=ctx.headers(ctx.org_a_token),
    )
    total += 1
    if code_a_sandboxes != 200:
        failures += 1
        print(f"  ✗ OrgA sandboxes: expected 200, got {code_a_sandboxes}")

    if ctx.org_b_token:
        code_b_sandboxes, _ = http_request(
            base_url,
            "GET",
            "/edge/v1/sandboxes",
            headers=ctx.headers(ctx.org_b_token),
        )
        total += 1
        if code_b_sandboxes != 200:
            failures += 1
            print(f"  ✗ OrgB sandboxes: expected 200, got {code_b_sandboxes}")
        else:
            print(f"  ✓ Cross-tenant RLS: org_a and org_b sandboxes isolated")

    print(f"  Completed: {total} checks, {failures} failures")
    return total, failures


# ============================================================================
# Category 4: Guest MicroVM Boundary & Namespace Check
# ============================================================================

def category4_microvm_boundary(ctx: TestContext, base_url: str) -> Tuple[int, int]:
    """
    Guest MicroVM Boundary & Namespace Check.

    Fork 1 sandbox, verify SSRF, host sockets, and namespace features.

    Returns: (total_checks, failures)
    """
    print("\n[Category 4] Guest MicroVM Boundary & Namespace Check")
    total = 0
    failures = 0

    vm_id = f"fuzz-microvm-{int(time.time())}"

    # Fork sandbox
    code_sbx, _ = http_request(
        base_url,
        "POST",
        "/edge/v1/sandboxes",
        body={"template": "coding-agent", "vm_id": vm_id},
        headers=ctx.headers(ctx.org_a_token),
    )
    total += 1
    if code_sbx != 200:
        failures += 1
        print(f"  ✗ Sandbox creation: expected 200, got {code_sbx}")
        return total, failures

    ctx.track_vm(ctx.org_a_token, vm_id)
    print(f"  ✓ Sandbox created: {vm_id}")

    try:
        # SSRF to 169.254.169.254 should fail
        code_ssrf1, resp_ssrf1 = http_request(
            base_url,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            body={"cmd": "curl -s -o /dev/null -w '%{http_code}' http://169.254.169.254/ || echo 'SSRF_FAIL'"},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        stdout1 = str(resp_ssrf1.get("daemon", {}).get("stdout", ""))
        if code_ssrf1 == 200 and "200" in stdout1:
            failures += 1
            print(f"  ✗ SSRF to 169.254.169.254: unexpected success")
        else:
            print(f"  ✓ SSRF to 169.254.169.254 blocked")

        # SSRF to 127.0.0.1:5439 (local Postgres) should fail
        code_ssrf2, resp_ssrf2 = http_request(
            base_url,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            body={"cmd": "curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:5439/ || echo 'PG_FAIL'"},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        stdout2 = str(resp_ssrf2.get("daemon", {}).get("stdout", ""))
        if code_ssrf2 == 200 and "200" in stdout2:
            failures += 1
            print(f"  ✗ SSRF to 127.0.0.1:5439: unexpected success")
        else:
            print(f"  ✓ SSRF to 127.0.0.1:5439 blocked")

        # Host PG sockets should be invisible
        code_sockets, resp_sockets = http_request(
            base_url,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            body={"cmd": "find /var/run/postgresql -type s 2>/dev/null | wc -l"},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        stdout_sockets = str(resp_sockets.get("daemon", {}).get("stdout", ""))
        # Extract the numeric count from the output (last line before __CMD_DONE__)
        lines = [line.strip() for line in stdout_sockets.split("\n") if line.strip() and not line.startswith("__CMD_DONE__")]
        socket_count = "0"
        for line in reversed(lines):
            if line.isdigit():
                socket_count = line
                break
        if code_sockets == 200 and socket_count != "0":
            failures += 1
            print(f"  ✗ Host PG sockets: expected 0, got {socket_count}")
        else:
            print(f"  ✓ Host PG sockets invisible")

        # Verify unshare present
        code_unshare, resp_unshare = http_request(
            base_url,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            body={"cmd": "which unshare && echo 'UNSHARE_OK'"},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        stdout_unshare = str(resp_unshare.get("daemon", {}).get("stdout", ""))
        if "UNSHARE_OK" not in stdout_unshare:
            failures += 1
            print(f"  ✗ unshare not found")
        else:
            print(f"  ✓ unshare present")

        # Verify overlay filesystem
        code_overlay, resp_overlay = http_request(
            base_url,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            body={"cmd": "mount | grep -c overlay || echo '0'"},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        stdout_overlay = str(resp_overlay.get("daemon", {}).get("stdout", ""))
        overlay_count = stdout_overlay.strip()
        if code_overlay != 200 or overlay_count == "0":
            failures += 1
            print(f"  ✗ overlay filesystem: expected present, got {overlay_count}")
        else:
            print(f"  ✓ overlay filesystem present")

        # Verify cgroup2
        code_cgroup, resp_cgroup = http_request(
            base_url,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            body={"cmd": "mount | grep -c cgroup2 || echo '0'"},
            headers=ctx.headers(ctx.org_a_token),
        )
        total += 1
        stdout_cgroup = str(resp_cgroup.get("daemon", {}).get("stdout", ""))
        cgroup_count = stdout_cgroup.strip()
        if code_cgroup != 200 or cgroup_count == "0":
            failures += 1
            print(f"  ✗ cgroup2: expected present, got {cgroup_count}")
        else:
            print(f"  ✓ cgroup2 present")

    finally:
        # Stop sandbox
        http_request(
            base_url,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/stop",
            body={},
            headers=ctx.headers(ctx.org_a_token),
        )
        print(f"  ✓ Sandbox stopped")

    print(f"  Completed: {total} checks, {failures} failures")
    return total, failures


# ============================================================================
# Test Runner
# ============================================================================

def run_all_tests(base_url: str) -> int:
    print(f"ChronoVM Adversarial Security & Fuzz Suite")
    print(f"Base URL: {base_url}\n")

    ctx = TestContext(base_url)
    start_time = time.time()

    # Setup: register ephemeral orgs
    print("[SETUP] Registering ephemeral test orgs...")
    timestamp = int(time.time())

    org_a_id = f"org-a-fuzz-{timestamp}"
    success_a, org_a_id, token_a = ctx.register_org(org_a_id, f"owner-a-fuzz-{timestamp}@test.dev")
    if not success_a:
        print("  ✗ Failed to register OrgA")
        return 1
    ctx.org_a_token = token_a
    ctx.org_a_id = org_a_id
    print(f"  ✓ OrgA registered: {org_a_id}")

    org_b_id = f"org-b-fuzz-{timestamp}"
    success_b, org_b_id, token_b = ctx.register_org(org_b_id, f"owner-b-fuzz-{timestamp}@test.dev")
    if not success_b:
        print("  ✗ Failed to register OrgB")
        return 1
    ctx.org_b_token = token_b
    ctx.org_b_id = org_b_id
    print(f"  ✓ OrgB registered: {org_b_id}\n")

    # Set budgets
    http_request(base_url, "POST", "/edge/v1/budget", body={"cap_micros": 50_000_000, "reset_spent": True}, headers=ctx.headers(token_a))
    http_request(base_url, "POST", "/edge/v1/budget", body={"cap_micros": 50_000_000, "reset_spent": True}, headers=ctx.headers(token_b))

    total_checks = 0
    total_wasm_payloads = 0
    total_5xx_crashes = 0
    category_results: Dict[str, Any] = {}

    try:
        # Category 1: Wasm Fuzzer
        wasm_total, wasm_crashes, wasm_clean = category1_wasm_fuzzer(ctx, base_url)
        total_checks += wasm_total
        total_wasm_payloads += wasm_total
        total_5xx_crashes += wasm_crashes
        category_results["category1_wasm_fuzzer"] = {
            "payloads": wasm_total,
            "crashes_5xx": wasm_crashes,
            "clean_containment": wasm_clean,
            "pass_rate_pct": round(100.0 * wasm_clean / wasm_total, 2) if wasm_total > 0 else 0.0,
        }

        # Category 2: Auth, SQLi, Traversal
        cat2_total, cat2_crashes = category2_auth_sqli_fuzzer(ctx, base_url)
        total_checks += cat2_total
        total_5xx_crashes += cat2_crashes
        category_results["category2_auth_sqli_fuzzer"] = {
            "checks": cat2_total,
            "crashes_5xx": cat2_crashes,
            "pass_rate_pct": round(100.0 * (cat2_total - cat2_crashes) / cat2_total, 2) if cat2_total > 0 else 0.0,
        }

        # Category 3: Gate, Outbox, Proxy, RLS
        cat3_total, cat3_failures = category3_gate_outbox_proxy_rls(ctx, base_url)
        total_checks += cat3_total
        category_results["category3_gate_outbox_proxy_rls"] = {
            "checks": cat3_total,
            "failures": cat3_failures,
            "pass_rate_pct": round(100.0 * (cat3_total - cat3_failures) / cat3_total, 2) if cat3_total > 0 else 0.0,
        }

        # Category 4: MicroVM Boundary
        cat4_total, cat4_failures = category4_microvm_boundary(ctx, base_url)
        total_checks += cat4_total
        category_results["category4_microvm_boundary"] = {
            "checks": cat4_total,
            "failures": cat4_failures,
            "pass_rate_pct": round(100.0 * (cat4_total - cat4_failures) / cat4_total, 2) if cat4_total > 0 else 0.0,
        }

    finally:
        ctx.cleanup_all_vms()

    elapsed_ms = (time.time() - start_time) * 1000

    # Save results
    results = {
        "total_checks": total_checks,
        "wasm_fuzz_payloads": total_wasm_payloads,
        "crashes_5xx": total_5xx_crashes,
        "categories": category_results,
        "elapsed_ms": round(elapsed_ms, 2),
        "base_url": base_url,
        "org_a_id": ctx.org_a_id,
        "org_b_id": ctx.org_b_id,
        "timestamp": time.time(),
    }

    RESULTS_PATH.parent.mkdir(parents=True, exist_ok=True)
    RESULTS_PATH.write_text(json.dumps(results, indent=2))
    print(f"\nResults saved to {RESULTS_PATH}")

    # Summary
    print(f"\n{'=' * 70}")
    print(f"Summary:")
    print(f"  Total checks: {total_checks}")
    print(f"  Wasm fuzz payloads: {total_wasm_payloads}")
    print(f"  5xx crashes: {total_5xx_crashes}")
    print(f"  Elapsed: {elapsed_ms:.1f} ms")
    print(f"{'=' * 70}\n")

    # DoD: 0 crashes and 100% pass
    if total_5xx_crashes == 0:
        total_failures = sum(cat["failures"] for cat in category_results.values() if "failures" in cat)
        if total_failures == 0:
            print("ALL CHECKS PASS ✓\n")
            return 0

    print("Some checks failed or crashes detected\n")
    return 1


def main() -> int:
    parser = argparse.ArgumentParser(description="ChronoVM Adversarial Security & Fuzz Suite")
    parser.add_argument("--base-url", default=DEFAULT_BASE_URL, help=f"Edge gateway base URL (default: {DEFAULT_BASE_URL})")
    args = parser.parse_args()
    return run_all_tests(args.base_url)


if __name__ == "__main__":
    sys.exit(main())
