#!/usr/bin/env python3
"""Reference AXVORA stdio plugin (Python): capability negotiation only.

Reads newline-delimited JSON-RPC 2.0 requests on stdin and writes one
response line per request on stdout. Implements method ``axvora.negotiate``
with the same contract semantics as the Rust fixture in
``axvora_harness::contracts``: version and required-capability checks with
explicit error codes (-32001 unsupported version, -32002 missing
capabilities, -32601 unknown method). Exits on EOF.
"""

import json
import sys

SUPPORTED_VERSION = 1


def error(rid, code, message):
    return {"jsonrpc": "2.0", "id": rid, "error": {"code": code, "message": message}}


def handle(request):
    rid = request.get("id")
    if request.get("jsonrpc") != "2.0":
        return error(rid, -32600, "missing or invalid jsonrpc version")
    if request.get("method") != "axvora.negotiate":
        return error(rid, -32601, "method not found")
    params = request.get("params") or {}
    manifest = params.get("manifest") or {}
    if manifest.get("contract_version") != SUPPORTED_VERSION:
        return error(rid, -32001, "unsupported contract version")
    advertised = set(manifest.get("capabilities") or [])
    required = params.get("required") or []
    missing = [c for c in required if c not in advertised]
    if missing:
        return error(rid, -32002, "missing capabilities: " + ",".join(sorted(missing)))
    return {
        "jsonrpc": "2.0",
        "id": rid,
        "result": {
            "contract_version": SUPPORTED_VERSION,
            "negotiated": sorted(set(required)),
        },
    }


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            request = json.loads(line)
        except json.JSONDecodeError:
            response = error(None, -32700, "parse error")
        else:
            response = handle(request)
        sys.stdout.write(json.dumps(response) + "\n")
        sys.stdout.flush()


if __name__ == "__main__":
    main()
