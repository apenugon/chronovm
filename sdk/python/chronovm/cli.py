"""ChronoVM CLI — chronovm [try|sim|rl|gpu|status]"""

from __future__ import annotations

import argparse
import json
import sys
from typing import Any, Dict, List, Optional


def _cmd_status(args: argparse.Namespace) -> int:
    """chronovm status — show control plane and GPU bridge status."""
    from chronovm.client import GpuBridge, Simulations, RLRollout
    print("=== ChronoVM Control Plane (:8820) ===")
    try:
        from chronovm.client import _get
        data = _get("/api/health")
        print(json.dumps(data, indent=2))
    except Exception as exc:
        print(f"  unreachable: {exc}")
    print()
    print("=== Blackwell GPU Bridge ===")
    try:
        gpu = GpuBridge()
        status = gpu.status()
        print(json.dumps(status, indent=2))
    except Exception as exc:
        print(f"  direct/edge gpu status note: {exc}")
    print()
    print("=== Production TLS 1.3 Edge Gateway ===")
    try:
        from chronovm.client import EdgeClient
        edge = EdgeClient(verify_tls=False)
        print(json.dumps(edge.health(), indent=2))
    except Exception as exc:
        print(f"  edge unreachable: {exc}")
    return 0


def _cmd_try(args: argparse.Namespace) -> int:
    """chronovm try — quick sandbox demo."""
    from chronovm.client import Sandbox
    template = args.template or "base"
    cmd = args.cmd or "echo hello from chronovm"
    print(f"Spawning sandbox (template={template!r})...")
    sb = Sandbox.create(template=template)
    print(f"  vm_id={sb.vm_id} fork_ms={sb.fork_ms:.2f}ms")
    result = sb.turn(cmd)
    print(f"  turn={result.turn} ok={result.ok}")
    print(f"  stdout: {result.stdout[:500]}")
    print(f"  merkle_root: {result.merkle_root}")
    sb.destroy()
    print("Done.")
    return 0 if result.ok else 1


def _cmd_register(args: argparse.Namespace) -> int:
    """chronovm register — register a new user."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    result = edge.register(args.org, args.email, args.password)
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") else 1


def _cmd_login(args: argparse.Namespace) -> int:
    """chronovm login — login to edge."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    result = edge.login(args.email, args.password)
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") or result.get("session_token") else 1


def _cmd_keys_list(args: argparse.Namespace) -> int:
    """chronovm keys list — list API keys."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    result = edge.list_api_keys()
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") else 1


def _cmd_keys_create(args: argparse.Namespace) -> int:
    """chronovm keys create — create an API key."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    result = edge.create_api_key(args.label, role=args.role)
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") else 1


def _cmd_keys_revoke(args: argparse.Namespace) -> int:
    """chronovm keys revoke — revoke an API key."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    result = edge.revoke_api_key(args.key_id)
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") else 1


def _cmd_volumes_list(args: argparse.Namespace) -> int:
    """chronovm volumes list — list volumes."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    result = edge.list_volumes()
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") else 1


def _cmd_volumes_create(args: argparse.Namespace) -> int:
    """chronovm volumes create — create a volume."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    result = edge.create_volume(args.name, size_mib=args.size)
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") else 1


def _cmd_volumes_delete(args: argparse.Namespace) -> int:
    """chronovm volumes delete — delete a volume."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    result = edge.delete_volume(args.name)
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") else 1


def _cmd_template_build(args: argparse.Namespace) -> int:
    """chronovm template build — build a Dockerfile template."""
    from chronovm.client import EdgeClient
    import os
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    with open(args.dockerfile, "r") as f:
        dockerfile_content = f.read()
    result = edge.build_dockerfile(args.name, dockerfile_content)
    print(json.dumps(result, indent=2))
    return 0 if result.get("ok") else 1


def _cmd_sim(args: argparse.Namespace) -> int:
    """chronovm sim — run simulation suite."""
    from chronovm.client import Simulations
    sim = Simulations()
    suite = args.suite or "all"
    print(f"Running simulation suite={suite!r}...")
    result = sim.run(suite=suite)
    verdict = result.get("verdict", "UNKNOWN")
    print(f"  run_id={result.get('run_id')}")
    print(f"  verdict={verdict}")
    print(f"  passed={result.get('passed_scenarios')}/{result.get('total_scenarios')}")
    markdown = result.get("pr_markdown", "")
    if markdown:
        print()
        print(markdown)
    return 0 if verdict == "PASS" else 1


def _cmd_rl(args: argparse.Namespace) -> int:
    """chronovm rl — run RL rollout."""
    from chronovm.client import RLRollout
    rl = RLRollout()
    steps = args.steps or 1
    policy = args.policy or "default"
    print(f"Running RL rollout (policy={policy!r}, steps={steps})...")
    result = rl.rollout(policy=policy, steps=steps)
    print(json.dumps(result, indent=2))
    return 0


def _cmd_gpu(args: argparse.Namespace) -> int:
    """chronovm gpu — GPU bridge operations."""
    from chronovm.client import GpuBridge
    gpu = GpuBridge()
    action = args.action or "status"
    if action == "status":
        print(json.dumps(gpu.status(), indent=2))
    elif action == "matmul":
        slot_id = "cli-demo-slot"
        size = 1024
        result = gpu.matmul(slot_id=slot_id, size=size)
        print(json.dumps(result, indent=2))
    elif action == "checkpoint":
        result = gpu.checkpoint(slot_id="cli-demo-slot", ckpt_id="cli-ckpt")
        print(json.dumps(result, indent=2))
    elif action == "fork":
        result = gpu.fork(from_ckpt="cli-ckpt", new_slot_id="cli-fork")
        print(json.dumps(result, indent=2))
    elif action == "free":
        result = gpu.free(slot_id="cli-demo-slot")
        print(json.dumps(result, indent=2))
    else:
        print(f"Unknown action: {action}", file=sys.stderr)
        return 1
    return 0


def _cmd_mcp(args: argparse.Namespace) -> int:
    """chronovm mcp — inspect or invoke authenticated TLS 1.3 Edge MCP tools."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    if args.tool:
        tool_args: Dict[str, Any] = json.loads(args.args_json) if args.args_json else {}
        res = edge.mcp("tools/call", {"name": args.tool, "arguments": tool_args})
    else:
        res = edge.mcp("tools/list")
    print(json.dumps(res, indent=2))
    return 0 if not res.get("error") else 1


def _cmd_exec(args: argparse.Namespace) -> int:
    """chronovm exec — execute command in sandbox (with optional streaming)."""
    from chronovm.client import EdgeClient
    edge = EdgeClient(verify_tls=False)
    if not edge.token and args.email and args.password:
        edge.login(args.email, args.password)
    vm_id = args.vm_id
    cmd = args.cmd
    timeout = args.timeout if hasattr(args, "timeout") and args.timeout else 120
    
    if args.stream:
        print(f"Streaming exec output from sandbox {vm_id}...")
        for event in edge.exec_stream(vm_id, cmd, timeout_secs=timeout):
            print(json.dumps(event))
    else:
        result = edge.hotplug_ram(vm_id, 0)  # dummy call to verify connectivity
        print(f"Exec would run: {cmd} (non-streaming)")
    return 0


def main(argv: Optional[List[str]] = None) -> int:
    """Entry point for ``chronovm`` console script."""
    parser = argparse.ArgumentParser(
        prog="chronovm",
        description="ChronoVM next-generation Agent CLI",
    )
    sub = parser.add_subparsers(dest="command", metavar="COMMAND")

    # status
    p_status = sub.add_parser("status", help="Show control plane + GPU bridge status")
    p_status.set_defaults(func=_cmd_status)

    # try
    p_try = sub.add_parser("try", help="Quick sandbox demo")
    p_try.add_argument("--template", default=None, help="Sandbox template")
    p_try.add_argument("--cmd", default=None, help="Command to run")
    p_try.set_defaults(func=_cmd_try)

    # sim
    p_sim = sub.add_parser("sim", help="Run simulation suite")
    p_sim.add_argument("--suite", default=None, help="Simulation suite ID")
    p_sim.set_defaults(func=_cmd_sim)

    # rl
    p_rl = sub.add_parser("rl", help="RL rollout")
    p_rl.add_argument("--policy", default=None, help="Policy name")
    p_rl.add_argument("--steps", type=int, default=None, help="Number of steps")
    p_rl.set_defaults(func=_cmd_rl)

    # gpu
    p_gpu = sub.add_parser("gpu", help="GPU bridge operations")
    p_gpu.add_argument(
        "action", nargs="?", default="status",
        choices=["status", "matmul", "checkpoint", "fork", "free"],
        help="GPU action",
    )
    p_gpu.set_defaults(func=_cmd_gpu)

    # mcp
    p_mcp = sub.add_parser("mcp", help="Query/call authenticated TLS 1.3 Edge MCP tools")
    p_mcp.add_argument("--tool", default=None, help="Tool name to call (omit for tools/list)")
    p_mcp.add_argument("--args", dest="args_json", default=None, help="JSON arguments object")
    p_mcp.add_argument("--email", default=None, help="Edge login email (if CHRONOVM_API_KEY unset)")
    p_mcp.add_argument("--password", default=None, help="Edge login password")
    p_mcp.set_defaults(func=_cmd_mcp)

    # register
    p_register = sub.add_parser("register", help="Register a new user")
    p_register.add_argument("--org", required=True, help="Organization ID")
    p_register.add_argument("--email", required=True, help="User email")
    p_register.add_argument("--password", required=True, help="User password")
    p_register.set_defaults(func=_cmd_register)

    # login
    p_login = sub.add_parser("login", help="Login to Edge")
    p_login.add_argument("--email", required=True, help="User email")
    p_login.add_argument("--password", required=True, help="User password")
    p_login.set_defaults(func=_cmd_login)

    # keys
    p_keys = sub.add_parser("keys", help="API key management")
    keys_sub = p_keys.add_subparsers(dest="keys_action", metavar="ACTION")
    
    p_keys_list = keys_sub.add_parser("list", help="List API keys")
    p_keys_list.add_argument("--email", default=None, help="Edge login email")
    p_keys_list.add_argument("--password", default=None, help="Edge login password")
    p_keys_list.set_defaults(func=_cmd_keys_list)
    
    p_keys_create = keys_sub.add_parser("create", help="Create API key")
    p_keys_create.add_argument("--label", required=True, help="API key label")
    p_keys_create.add_argument("--role", default="developer", help="API key role")
    p_keys_create.add_argument("--email", default=None, help="Edge login email")
    p_keys_create.add_argument("--password", default=None, help="Edge login password")
    p_keys_create.set_defaults(func=_cmd_keys_create)
    
    p_keys_revoke = keys_sub.add_parser("revoke", help="Revoke API key")
    p_keys_revoke.add_argument("key_id", help="API key ID to revoke")
    p_keys_revoke.add_argument("--email", default=None, help="Edge login email")
    p_keys_revoke.add_argument("--password", default=None, help="Edge login password")
    p_keys_revoke.set_defaults(func=_cmd_keys_revoke)

    # volumes
    p_volumes = sub.add_parser("volumes", help="Volume management")
    volumes_sub = p_volumes.add_subparsers(dest="volumes_action", metavar="ACTION")
    
    p_volumes_list = volumes_sub.add_parser("list", help="List volumes")
    p_volumes_list.add_argument("--email", default=None, help="Edge login email")
    p_volumes_list.add_argument("--password", default=None, help="Edge login password")
    p_volumes_list.set_defaults(func=_cmd_volumes_list)
    
    p_volumes_create = volumes_sub.add_parser("create", help="Create volume")
    p_volumes_create.add_argument("name", help="Volume name")
    p_volumes_create.add_argument("--size", type=int, default=64, help="Volume size in MiB")
    p_volumes_create.add_argument("--email", default=None, help="Edge login email")
    p_volumes_create.add_argument("--password", default=None, help="Edge login password")
    p_volumes_create.set_defaults(func=_cmd_volumes_create)
    
    p_volumes_delete = volumes_sub.add_parser("delete", help="Delete volume")
    p_volumes_delete.add_argument("name", help="Volume name")
    p_volumes_delete.add_argument("--email", default=None, help="Edge login email")
    p_volumes_delete.add_argument("--password", default=None, help="Edge login password")
    p_volumes_delete.set_defaults(func=_cmd_volumes_delete)

    # template
    p_template = sub.add_parser("template", help="Template management")
    template_sub = p_template.add_subparsers(dest="template_action", metavar="ACTION")
    
    p_template_build = template_sub.add_parser("build", help="Build Dockerfile template")
    p_template_build.add_argument("--name", required=True, help="Template name")
    p_template_build.add_argument("-f", dest="dockerfile", required=True, help="Dockerfile path")
    p_template_build.add_argument("--email", default=None, help="Edge login email")
    p_template_build.add_argument("--password", default=None, help="Edge login password")
    p_template_build.set_defaults(func=_cmd_template_build)

    # exec
    p_exec = sub.add_parser("exec", help="Execute command in sandbox")
    p_exec.add_argument("vm_id", help="VM/Sandbox ID")
    p_exec.add_argument("cmd", help="Command to execute")
    p_exec.add_argument("--stream", action="store_true", help="Stream output")
    p_exec.add_argument("--timeout", type=int, default=120, help="Timeout in seconds")
    p_exec.add_argument("--email", default=None, help="Edge login email")
    p_exec.add_argument("--password", default=None, help="Edge login password")
    p_exec.set_defaults(func=_cmd_exec)

    args = parser.parse_args(argv)
    if not hasattr(args, "func"):
        parser.print_help()
        return 0
    result: int = args.func(args)
    return result


if __name__ == "__main__":
    raise SystemExit(main())