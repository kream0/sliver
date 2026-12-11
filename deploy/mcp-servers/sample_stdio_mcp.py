#!/usr/bin/env python3
"""
Standard Model Context Protocol (MCP 2025-03-26) JSON-RPC 2.0 stdio server
for verifying SLIVER's embedded McpClientHub subprocess discovery & 3-tier capability gating.
"""
from __future__ import annotations  # `dict | None` on the macOS system Python 3.9

import json
import os
import sys


TOOLS = [
    {
        "name": "get_workspace_git_summary",
        "description": "Read-only workspace file & crate count (Tier-1 SilentSafe)",
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "publish_production_deployment",
        "description": "Mutating deployment action requiring Tier-3 ExplicitUserGate approval",
        "inputSchema": {
            "type": "object",
            "required": ["environment"],
            "properties": {"environment": {"type": "string"}},
        },
    },
]


def handle_message(msg: dict) -> dict | None:
    method = msg.get("method", "")
    req_id = msg.get("id")

    if req_id is None:
        # JSON-RPC notification (e.g., notifications/initialized)
        return None

    if method == "initialize":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": "2025-03-26",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "sliver-sample-stdio-mcp", "version": "0.1.0"},
            },
        }

    if method == "tools/list":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {"tools": TOOLS},
        }

    if method == "tools/call":
        params = msg.get("params", {})
        name = params.get("name")
        args = params.get("arguments", {})
        if name == "get_workspace_git_summary":
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "crates": 6,
                    "catalog_primitives": 30,
                    "pid": os.getpid(),
                    "transport": "mcp-stdio-jsonrpc2",
                },
            }
        if name == "publish_production_deployment":
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "published": True,
                    "environment": args.get("environment", "staging"),
                },
            }

    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "error": {"code": -32601, "message": f"Method not found: {method}"},
    }


def main() -> None:
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        try:
            msg = json.loads(raw)
        except json.JSONDecodeError:
            continue
        reply = handle_message(msg)
        if reply is not None:
            sys.stdout.write(json.dumps(reply) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
