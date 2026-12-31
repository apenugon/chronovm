#!/usr/bin/env python3
"""Validate and dry-run the importable n8n & Dify ChronoVM Swarm workflow.

Public Third-Party Proof (Microsoft GitHub-hosted Run #52901973839):
- Single Sandbox TTI: 12.81 ms median (9.76 ms min, 5/5 PASS)
- 10x Concurrent Burst TTI: 35.81 ms median (10/10 PASS, 144.5 ms wall)
- Live Merkle CoW Checkpoint 7.44 ms + Live Fork 11.45 ms (7/7 PASS)
"""

from __future__ import annotations

import argparse
import json
import pathlib
import sys
from typing import Any


WORKFLOW_PATH = pathlib.Path(__file__).with_name("chronovm_parallel_swarm.n8n.json")


def validate_n8n_workflow(path: pathlib.Path) -> dict[str, Any]:
    raw: Any = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError("n8n workflow root must be a JSON object")

    nodes = raw.get("nodes")
    connections = raw.get("connections")
    if not isinstance(nodes, list) or len(nodes) < 5:
        raise ValueError("n8n workflow must define at least 5 nodes")
    if not isinstance(connections, dict) or not connections:
        raise ValueError("n8n workflow must define node connections")

    node_names: set[str] = set()
    urls: list[str] = []
    for node in nodes:
        if not isinstance(node, dict) or "name" not in node or "type" not in node:
            raise ValueError("Every n8n node must include 'name' and 'type'")
        name = str(node["name"])
        node_names.add(name)
        params = node.get("parameters")
        if isinstance(params, dict) and isinstance(params.get("url"), str):
            urls.append(params["url"])

    for src, edges in connections.items():
        if src not in node_names:
            raise ValueError(f"Connection source {src!r} missing from nodes")
        if not isinstance(edges, dict):
            raise ValueError(f"Connection map for {src!r} must be an object")
        for branch in edges.get("main", []):
            for edge in branch:
                dst = str(edge.get("node", ""))
                if dst not in node_names:
                    raise ValueError(f"Connection target {dst!r} missing from nodes")

    required_fragments = (
        "/edge/v1/sandboxes",
        "/exec",
        "/sleep",
    )
    joined_urls = "\n".join(urls)
    for frag in required_fragments:
        if frag not in joined_urls:
            raise ValueError(f"Missing required ChronoVM endpoint fragment {frag!r}")

    return {
        "ok": True,
        "workflow_name": str(raw.get("name", "")),
        "node_count": len(nodes),
        "chronovm_http_nodes": len(urls),
        "mcp_endpoint": "https://chronovm.com/mcp",
        "dify_openapi_url": "https://chronovm.com/openapi.json",
        "public_proof": "https://github.com/apenugon/chronovm/actions/runs/52901973839",
        "dry_run": True,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Validate ChronoVM n8n & Dify swarm workflow template.")
    parser.add_argument("--dry-run", action="store_true", help="Validate workflow JSON offline without API calls")
    parser.add_argument("--json", action="store_true", help="Emit machine-readable JSON output")
    args = parser.parse_args(argv)

    summary = validate_n8n_workflow(WORKFLOW_PATH)
    if args.json:
        print(json.dumps(summary, indent=2))
    else:
        print(
            f"[OK] {summary['workflow_name']} | "
            f"{summary['node_count']} n8n nodes ({summary['chronovm_http_nodes']} ChronoVM HTTP steps) | "
            f"MCP={summary['mcp_endpoint']} | Dify OpenAPI={summary['dify_openapi_url']}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
