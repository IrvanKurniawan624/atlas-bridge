"""Controller-side forced SSH command gateway.

No shell command or arguments are accepted from the SSH client.
"""

from __future__ import annotations

import json
import os
import signal
import sys
from pathlib import Path

from atlas_bridge import protocol
from atlas_bridge.config import get_queue_dir
from atlas_bridge.endpoint import MAX_REQUEST_BYTES, dispatch


def main() -> None:
    """Process one JSON envelope (`{agent, request}`) from stdin."""
    os.umask(0o077)
    if hasattr(signal, "SIGALRM"):
        signal.alarm(20)
    try:
        if os.environ.get("SSH_ORIGINAL_COMMAND"):
            raise ValueError("unexpected SSH_ORIGINAL_COMMAND")
        line = sys.stdin.buffer.readline(MAX_REQUEST_BYTES + 1)
        if not line or len(line) > MAX_REQUEST_BYTES:
            raise ValueError("invalid request size")
        req = json.loads(line)
        if not isinstance(req, dict) or set(req) != {"agent", "request"}:
            raise ValueError("invalid envelope")
        if req["agent"] not in protocol.AGENTS:
            raise ValueError("unknown agent")
        queue_dir = get_queue_dir(Path(__file__).resolve().parent / "queue")
        data = dispatch(queue_dir, req["agent"], "atlas", req["request"])
        print(json.dumps({"ok": True, "result": data}))
    except Exception:
        print(json.dumps({"ok": False, "error": "Rejected by Atlas endpoint"}))
        sys.exit(1)
    finally:
        if hasattr(signal, "SIGALRM"):
            signal.alarm(0)


if __name__ == "__main__":
    main()
