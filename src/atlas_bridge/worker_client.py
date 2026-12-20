"""Linux local worker socket client.

Connects to the abstract AF_UNIX worker socket and verifies the server's peer UID
against ATLAS_SERVER_USER via SO_PEERCRED.
"""

from __future__ import annotations

import argparse
import json
import os
import socket
import struct
import sys
from typing import Any

from atlas_bridge import protocol
from atlas_bridge.config import get_server_user, get_socket_name
from atlas_bridge.endpoint import MAX_REQUEST_BYTES

SOCKET_TIMEOUT_SECONDS = 4
MAX_RESPONSE_BYTES = 524288


def call(query: dict[str, Any]) -> dict[str, Any]:
    """Send one JSON request over the abstract AF_UNIX socket and verify server identity."""
    import pwd

    raw = json.dumps(query).encode("utf-8") + b"\n"
    if len(raw) > MAX_REQUEST_BYTES + 1:
        raise ValueError("oversized request")

    server_user = get_server_user()
    socket_name = get_socket_name()
    expected_uid = pwd.getpwnam(server_user).pw_uid

    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(SOCKET_TIMEOUT_SECONDS)
        sock.connect(f"\0{socket_name}")
        peercred = sock.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12)
        uid = struct.unpack("3i", peercred)[1]
        if uid != expected_uid:
            raise RuntimeError("unexpected server UID")
        sock.sendall(raw)
        with sock.makefile("rb") as stream:
            line = stream.readline(MAX_RESPONSE_BYTES)
    if not line:
        raise RuntimeError("empty response from worker server")
    return json.loads(line)


def main() -> None:
    """CLI entry point accepting either a shorthand op ('health', 'peek', 'claim') or stdin JSON."""
    parser = argparse.ArgumentParser(
        prog="atlas-bridge-worker-client",
        description="Send one local worker RPC request over the Atlas Bridge Unix socket.",
    )
    parser.add_argument(
        "operation",
        nargs="?",
        choices=("health", "peek", "claim"),
        help="Optional shorthand operation; otherwise reads one JSON request from stdin.",
    )
    args = parser.parse_args()

    import pwd

    agent = pwd.getpwuid(os.getuid()).pw_name
    if agent not in protocol.AGENTS:
        sys.exit("Run from a configured worker agent account.")

    if args.operation:
        payload: dict[str, Any] = {"op": args.operation}
    else:
        raw = sys.stdin.buffer.readline(MAX_REQUEST_BYTES + 1)
        if not raw or len(raw) > MAX_REQUEST_BYTES:
            sys.exit("Invalid request size.")
        payload = json.loads(raw)

    res = call(payload)
    if res.get("ok") and payload.get("op") == "health":
        if res.get("result", {}).get("endpoint") != agent:
            sys.exit("Account mismatch.")
    print(json.dumps(res))
    sys.exit(0 if res.get("ok") else 1)


if __name__ == "__main__":
    main()
