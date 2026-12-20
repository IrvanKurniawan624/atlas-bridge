"""Linux local worker mailbox server.

Requires systemd socket activation supplying an abstract AF_UNIX listener on fd 3.
Authenticates calling local Unix accounts using SO_PEERCRED.
"""

from __future__ import annotations

import json
import os
import signal
import socket
import struct
from pathlib import Path

from atlas_bridge import protocol
from atlas_bridge.config import get_queue_dir
from atlas_bridge.endpoint import MAX_REQUEST_BYTES, dispatch

IDLE_TIMEOUT_SECONDS = 45
CLIENT_TIMEOUT_SECONDS = 3
REQUEST_ALARM_SECONDS = 7


def main() -> None:
    """Serve worker RPC requests until the idle timeout expires."""
    import pwd

    os.umask(0o077)
    if os.getenv("LISTEN_PID") != str(os.getpid()) or os.getenv("LISTEN_FDS") != "1":
        raise RuntimeError("socket activation required")

    uids = {pwd.getpwnam(agent).pw_uid: agent for agent in protocol.AGENTS}
    if len(uids) != len(protocol.AGENTS):
        raise RuntimeError("non-unique agent accounts")

    queue_dir = get_queue_dir(Path(__file__).resolve().parent / "queue")
    listener = socket.socket(fileno=3)
    listener.settimeout(IDLE_TIMEOUT_SECONDS)

    while True:
        try:
            conn, _ = listener.accept()
        except TimeoutError:
            return
        with conn:
            conn.settimeout(CLIENT_TIMEOUT_SECONDS)
            try:
                peercred = conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12)
                uid = struct.unpack("3i", peercred)[1]
                agent = uids[uid]
                if hasattr(signal, "SIGALRM"):
                    signal.alarm(REQUEST_ALARM_SECONDS)
                with conn.makefile("rb") as stream:
                    line = stream.readline(MAX_REQUEST_BYTES + 1)
                if not line or len(line) > MAX_REQUEST_BYTES:
                    raise ValueError("invalid request size")
                query = json.loads(line)
                result = dispatch(queue_dir, agent, "worker", query)
                data: dict[str, object] = {"ok": True, "result": result}
            except Exception:
                data = {"ok": False, "error": "Worker request rejected"}
            finally:
                if hasattr(signal, "SIGALRM"):
                    signal.alarm(0)
            try:
                conn.sendall(json.dumps(data).encode("utf-8") + b"\n")
            except OSError:
                pass


if __name__ == "__main__":
    main()
