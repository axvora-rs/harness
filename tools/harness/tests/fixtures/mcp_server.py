#!/usr/bin/env python3
"""Reference MCP server (stdio): initialize/ping/tools/list skeleton.

Mirrors the Rust `axvora_harness::mcp::handle_mcp_message` wire shapes.
Advertises no tools; executes nothing (protocol skeleton only).
"""

import json
import sys

SUPPORTED = ["2025-11-25", "2025-06-18", "2025-03-26"]


def handle(request):
    rid = request.get("id")
    method = request.get("method")
    params = request.get("params") or {}
    if method is None or str(method).startswith("notifications/"):
        return None
    if method == "initialize":
        version = params.get("protocolVersion")
        if version not in SUPPORTED:
            return {"jsonrpc": "2.0", "id": rid,
                    "error": {"code": -32001, "message": "unsupported protocol version"}}
        return {"jsonrpc": "2.0", "id": rid, "result": {
            "protocolVersion": version,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "axvora-reference", "version": "0.1.0"},
        }}
    if method == "ping":
        return {"jsonrpc": "2.0", "id": rid, "result": {}}
    if method == "tools/list":
        return {"jsonrpc": "2.0", "id": rid, "result": {"tools": [
            {"name": "axvora_echo", "description": "Echoes the provided message back (side-effect free).",
             "inputSchema": {"type": "object", "properties": {"message": {"type": "string"}}, "required": ["message"]}},
            {"name": "axvora_capabilities", "description": "Reports the negotiated AXVORA capability manifest (side-effect free).",
             "inputSchema": {"type": "object", "properties": {}}},
        ]}}
    if method == "tools/call":
        name = params.get("name")
        arguments = params.get("arguments") or {}
        if name == "axvora_echo":
            message = arguments.get("message")
            if not isinstance(message, str):
                return {"jsonrpc": "2.0", "id": rid, "result": {
                    "content": [{"type": "text", "text": "message (string) is required"}],
                    "structuredContent": {}, "isError": True}}
            return {"jsonrpc": "2.0", "id": rid, "result": {
                "content": [{"type": "text", "text": message}],
                "structuredContent": {"echo": message}, "isError": False}}
        if name == "axvora_capabilities":
            caps = ["tool_calling"]
            return {"jsonrpc": "2.0", "id": rid, "result": {
                "content": [{"type": "text", "text": ", ".join(caps)}],
                "structuredContent": {"capabilities": caps, "contract_version": 1},
                "isError": False}}
        return {"jsonrpc": "2.0", "id": rid,
                "error": {"code": -32602, "message": "unknown tool"}}
    return {"jsonrpc": "2.0", "id": rid,
            "error": {"code": -32601, "message": "method not found"}}


def main():
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            request = json.loads(line)
        except json.JSONDecodeError:
            print(json.dumps({"jsonrpc": "2.0", "id": None,
                              "error": {"code": -32700, "message": "parse error"}}), flush=True)
            continue
        response = handle(request)
        if response is not None:
            print(json.dumps(response), flush=True)


if __name__ == "__main__":
    main()
