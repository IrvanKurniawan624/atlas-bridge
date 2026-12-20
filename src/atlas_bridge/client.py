"""Atlas Bridge SSH CLI client.

Each SSH alias (default `<prefix><agent>`) must map to its own forced endpoint.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import time
from pathlib import Path
from typing import Any

from atlas_bridge import protocol
from atlas_bridge.config import get_ssh_alias_prefix


def call(agent: str, query: dict[str, Any], *, alias_prefix: str | None = None) -> Any:
    """Invoke one RPC operation over a restricted SSH alias."""
    protocol.check(agent in protocol.AGENTS, "unknown recipient")
    prefix = get_ssh_alias_prefix(alias_prefix)
    alias = f"{prefix}{agent}"
    result = subprocess.run(
        [
            "ssh",
            "-T",
            "-a",
            "-x",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ClearAllForwardings=yes",
            alias,
        ],
        input=json.dumps(query, ensure_ascii=False) + "\n",
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=20,
    )
    if result.returncode:
        raise RuntimeError(
            "SSH or bridge error. Retry the same saved event if delivery is uncertain."
        )
    msg = json.loads(result.stdout)
    protocol.check(isinstance(msg, dict) and msg.get("ok") is True, "request rejected")
    return msg["result"]


def _write_exclusive_private(path: Path, data: dict[str, Any]) -> None:
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
    fd = os.open(path, flags, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        json.dump(data, handle, ensure_ascii=False)


def run_cli(argv: list[str] | None = None) -> Any:
    """Parse arguments and execute the requested client operation."""
    parser = argparse.ArgumentParser(
        prog="atlas-bridge-client",
        description="Prepare, send, inspect, list, or wait on Atlas Bridge conversations via SSH.",
    )
    parser.add_argument("agent", choices=protocol.AGENTS, help="Target worker agent ID.")
    parser.add_argument(
        "operation",
        choices=("prepare", "send", "read", "list", "wait"),
        help="Client operation to perform.",
    )
    parser.add_argument("--runtime", help="Runtime label for prepare.")
    parser.add_argument("--summary", help="Short summary (max 240 UTF-8 bytes) for prepare.")
    parser.add_argument("--body", help="Message body (max 8192 UTF-8 bytes) for prepare.")
    parser.add_argument("--conversation", help="Conversation UUID for prepare/read/wait.")
    parser.add_argument(
        "--event",
        type=Path,
        help="Private local event JSON file for prepare (created exclusively) or send.",
    )
    parser.add_argument(
        "--handover",
        action="store_true",
        help="Mark prepared follow-up event as type 'handover'.",
    )
    parser.add_argument(
        "--seconds",
        type=int,
        default=60,
        help="Bounded wait time in seconds (0..300, default 60).",
    )
    parser.add_argument(
        "--ssh-prefix",
        default=None,
        help="Override ATLAS_SSH_ALIAS_PREFIX for SSH alias construction.",
    )
    args = parser.parse_args(argv)

    def read() -> dict[str, Any]:
        protocol.check(bool(args.conversation), "--conversation is required")
        return call(
            args.agent,
            {"op": "read", "conversation_id": args.conversation},
            alias_prefix=args.ssh_prefix,
        )

    if args.operation == "prepare":
        protocol.check(bool(args.runtime), "--runtime is required")
        protocol.check(bool(args.summary), "--summary is required")
        protocol.check(bool(args.body), "--body is required")
        protocol.check(args.event is not None, "--event is required")
        prev = read()["history"][-1] if args.conversation else None
        protocol.check(not prev or prev["source"] != protocol.ATLAS, "wait for agent reply")
        event = protocol.make(
            args.runtime,
            args.summary,
            args.body,
            prev,
            "handover" if args.handover else "request",
            agent=args.agent,
        )
        _write_exclusive_private(args.event, event)
        return {"conversation_id": event["conversation_id"], "task_id": event["task_id"]}

    if args.operation == "send":
        protocol.check(args.event is not None, "--event is required")
        with args.event.open(encoding="utf-8") as handle:
            event = json.load(handle)
        protocol.check(
            isinstance(event, dict) and event.get("target_agent") == args.agent,
            "wrong agent",
        )
        return call(args.agent, {"op": "send", "event": event}, alias_prefix=args.ssh_prefix)

    if args.operation == "list":
        return call(args.agent, {"op": "list"}, alias_prefix=args.ssh_prefix)

    deadline = time.monotonic() + min(300, max(args.seconds, 0))
    while True:
        response = read()
        if (
            args.operation == "read"
            or response["status"] not in ("pending", "claimed")
            or time.monotonic() >= deadline
        ):
            return response
        time.sleep(min(5, max(0, deadline - time.monotonic())))


def main() -> None:
    """CLI entry point printing formatted JSON output."""
    print(json.dumps(run_cli(), ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
