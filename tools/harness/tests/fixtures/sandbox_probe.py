#!/usr/bin/env python3
"""Sandbox probe plugin: attempts operations, reports per-op outcome.

Usage: sandbox_probe.py <port> <write_denied_path> <write_allowed_path>
For each stdin line, prints one line:
  write-denied:<ok|denied> write-allowed:<ok|denied> network:<ok|denied> read-etc:<ok|denied>
"""

import socket
import sys

port = int(sys.argv[1])
write_denied = sys.argv[2]
write_allowed = sys.argv[3]


def attempt(fn):
    try:
        fn()
        return "ok"
    except PermissionError:
        return "denied"
    except OSError:
        return "denied"


def report():
    results = {
        "write-denied": attempt(lambda: open(write_denied, "w").write("x")),
        "write-allowed": attempt(lambda: open(write_allowed, "w").write("y")),
        "network": attempt(lambda: socket.create_connection(("127.0.0.1", port), timeout=2)),
        "read-etc": attempt(lambda: open("/etc/passwd").read(1)),
    }
    return " ".join(f"{k}:{v}" for k, v in results.items())


def main():
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            request = __import__("json").loads(line)
        except Exception:
            request = {}
        if request.get("method") == "axvora.negotiate":
            params = request.get("params") or {}
            response = {
                "jsonrpc": "2.0",
                "id": request.get("id"),
                "result": {
                    "contract_version": 1,
                    "negotiated": params.get("required") or [],
                    "probe": report(),
                },
            }
            print(__import__("json").dumps(response), flush=True)
        else:
            print(report(), flush=True)


if __name__ == "__main__":
    main()
