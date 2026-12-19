#!/usr/bin/env python3
"""Reference ACP v1 agent (stdio): initialize + session lifecycle skeleton.

Mirrors the Rust `axvora_harness::acp::AcpAgent` wire shapes:
initialize (protocolVersion 1), session/new, session/prompt
(end_turn / cancelled after session/cancel), session/load.
Prompt handling executes no agent work (protocol skeleton only).
"""

import json
import sys

SUPPORTED_VERSION = 1
sessions = {}
counter = 0


def handle(request):
    global counter
    rid = request.get("id")
    method = request.get("method")
    params = request.get("params") or {}
    if method == "initialize":
        if params.get("protocolVersion") != SUPPORTED_VERSION:
            return {"jsonrpc": "2.0", "id": rid,
                    "error": {"code": -32022, "message": "unsupported protocol version"}}
        return {"jsonrpc": "2.0", "id": rid, "result": {
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": True,
                "promptCapabilities": {"image": True, "audio": True},
                "sessionCapabilities": {"resume": {}},
            },
            "authMethods": [],
        }}
    if method == "session/new":
        counter += 1
        session_id = f"axvora-session-{counter}"
        sessions[session_id] = {"cancelled": False}
        return {"jsonrpc": "2.0", "id": rid, "result": {"sessionId": session_id}}
    if method == "session/load":
        if params.get("sessionId") in sessions:
            return {"jsonrpc": "2.0", "id": rid, "result": {}}
        return {"jsonrpc": "2.0", "id": rid,
                "error": {"code": -32602, "message": "unknown session"}}
    if method == "session/prompt":
        session = sessions.get(params.get("sessionId"))
        if session is None:
            return {"jsonrpc": "2.0", "id": rid,
                    "error": {"code": -32602, "message": "unknown session"}}
        stop = "cancelled" if session["cancelled"] else "end_turn"
        return {"jsonrpc": "2.0", "id": rid, "result": {"stopReason": stop}}
    if method == "session/cancel":
        session = sessions.get(params.get("sessionId"))
        if session is not None:
            session["cancelled"] = True
        return None
    if rid is None:
        return None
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
