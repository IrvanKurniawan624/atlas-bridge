"""Persistent per-agent queue and RPC dispatcher.

Agent identity and role ('atlas' or 'worker') must be fixed by the trusted launcher,
never taken from untrusted message fields.
"""

from __future__ import annotations

import json
import os
import secrets
import sys
import tempfile
import time
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path
from typing import Any
from uuid import UUID

from atlas_bridge import protocol
from atlas_bridge.config import DEFAULT_LEASE_TTL, get_queue_dir

MAX_REQUEST_BYTES = 65536
MAX_CONVERSATIONS_PER_AGENT = 1000
MAX_ACTIVE_PER_AGENT = 20
MAX_REQUESTS_PER_MINUTE = 10
MAX_REQUEST_SKEW_SECONDS = 90
RETENTION_SECONDS = 30 * 86400
LIST_LIMIT = 50


@contextmanager
def locked(path: Path) -> Iterator[None]:
    """Acquire an exclusive advisory lock file across POSIX and Windows."""
    with path.open("a+b") as handle:
        if os.name == "nt":
            import msvcrt

            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_LOCK, 1)
            try:
                yield
            finally:
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(handle, fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(handle, fcntl.LOCK_UN)


def save(path: Path, data: dict[str, Any]) -> None:
    """Atomically write JSON with fsync and parent-directory fsync on POSIX."""
    fd, name = tempfile.mkstemp(dir=path.parent, prefix=".tmp-")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            json.dump(data, handle, ensure_ascii=False)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(name, path)
        if os.name != "nt":
            parent_fd = os.open(path.parent, os.O_RDONLY)
            try:
                os.fsync(parent_fd)
            finally:
                os.close(parent_fd)
    finally:
        if os.path.exists(name):
            os.unlink(name)


def status(record: dict[str, Any], *, now_wall: float | None = None) -> str:
    """Derive conversation state from stored history, cancellation, lease, and expiry."""
    last = record["history"][-1]
    if record.get("cancelled"):
        return "cancelled"
    if last["source"] != protocol.ATLAS:
        return str(last["type"])
    if protocol.instant(last["expires_at"]) <= protocol.utc():
        return "expired"
    current = time.time() if now_wall is None else now_wall
    if record.get("until", 0) > current:
        return "claimed"
    return "pending"


def _load_record(path: Path) -> dict[str, Any]:
    try:
        data = json.loads(path.read_bytes())
    except (OSError, ValueError) as exc:
        raise ValueError(f"corrupt queue entry: {path.name}") from exc
    if (
        not isinstance(data, dict)
        or not isinstance(data.get("history"), list)
        or not data["history"]
    ):
        raise ValueError(f"corrupt queue entry: {path.name}")
    return data


def listing(folder: Path) -> list[tuple[Any, Path, dict[str, Any]]]:
    """List conversations sorted by latest event time and prune old terminal records."""
    rows: list[tuple[Any, Path, dict[str, Any]]] = []
    cutoff = time.time() - RETENTION_SECONDS
    for path in folder.glob("*.json"):
        record = _load_record(path)
        if status(record) not in ("pending", "claimed") and path.stat().st_mtime < cutoff:
            path.unlink()
            continue
        rows.append((protocol.instant(record["history"][-1]["created_at"]), path, record))
    return sorted(rows, key=lambda item: item[0])


def _validate_uuid_str(value: Any, message: str = "invalid conversation") -> str:
    protocol.check(isinstance(value, str), message)
    try:
        parsed = UUID(value)
    except ValueError as exc:
        raise ValueError(message) from exc
    protocol.check(str(parsed) == value, message)
    return value


def dispatch(
    root: str | Path,
    agent: str,
    role: str,
    query: dict[str, Any],
) -> Any:
    """Dispatch one authenticated RPC operation against an agent's queue."""
    protocol.check(agent in protocol.AGENTS and role in ("atlas", "worker"), "invalid endpoint")
    protocol.check(isinstance(query, dict) and isinstance(query.get("op"), str), "invalid request")

    actor = protocol.ATLAS if role == "atlas" else agent
    op = query["op"]
    allowed = (
        ("send", "read", "list", "cancel", "health")
        if role == "atlas"
        else ("claim", "reply", "renew", "peek", "health")
    )
    protocol.check(op in allowed, "not permitted")

    folder = Path(root) / agent
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)

    with locked(folder / ".lock"):
        if op == "health":
            return {"endpoint": agent, "role": role, "version": protocol.PROTOCOL_VERSION}

        if op in ("claim", "list", "peek"):
            rows = listing(folder)
            if op == "list":
                return [
                    {
                        "conversation_id": path.stem,
                        "status": status(record),
                        "summary": record["history"][0]["summary"],
                    }
                    for _, path, record in rows[-LIST_LIMIT:]
                ]
            for _, path, record in rows:
                if status(record) != "pending":
                    continue
                if op == "peek":
                    return True
                record.update(lease=secrets.token_hex(24), until=time.time() + DEFAULT_LEASE_TTL)
                save(path, record)
                return {"lease": record["lease"], "history": record["history"]}
            return False if op == "peek" else None

        event = query.get("event") if isinstance(query.get("event"), dict) else {}
        if "event" in query and not isinstance(query["event"], dict):
            raise ValueError("invalid event payload")

        cid = _validate_uuid_str(event.get("conversation_id") or query.get("conversation_id"))
        path = folder / f"{cid}.json"
        record = _load_record(path) if path.exists() else {"history": []}
        history = record["history"]

        if op == "read":
            protocol.check(history, "unknown conversation")
            return {"status": status(record), "history": history}

        if op == "cancel":
            protocol.check(
                history and status(record) in ("pending", "cancelled"),
                "only unclaimed requests can be cancelled",
            )
            protocol.check(query.get("task_id") == history[-1]["task_id"], "stale cancellation")
            record["cancelled"] = True
            save(path, record)
            return {"status": "cancelled"}

        protocol.check(not record.get("cancelled"), "cancelled")

        if op == "reply":
            protocol.validate(event, actor)
            if event in history:
                return {"status": status(record), "duplicate": True}

        if op in ("reply", "renew"):
            lease = query.get("lease")
            protocol.check(
                history
                and status(record) == "claimed"
                and isinstance(lease, str)
                and isinstance(record.get("lease"), str)
                and secrets.compare_digest(record["lease"], lease),
                "invalid claim",
            )
            if op == "renew":
                record["until"] = time.time() + DEFAULT_LEASE_TTL
                save(path, record)
                return {"status": "claimed"}

        protocol.check(
            event.get("target_agent") == (agent if role == "atlas" else protocol.ATLAS),
            "wrong destination",
        )
        candidate = list(history)
        fresh = protocol.receive(candidate, event, actor)
        if fresh:
            if role == "atlas":
                rows = listing(folder)
                protocol.check(
                    len(rows) < MAX_CONVERSATIONS_PER_AGENT or path.exists(),
                    "queue full",
                )
                protocol.check(
                    sum(status(rec) in ("claimed", "pending") for _, _, rec in rows)
                    < MAX_ACTIVE_PER_AGENT,
                    "pending limit",
                )
                now_ts = time.time()
                recent_count = sum(
                    protocol.instant(item["created_at"]).timestamp() > now_ts - 60
                    for _, _, row in rows
                    for item in row["history"]
                    if item["source"] == protocol.ATLAS
                )
                protocol.check(recent_count < MAX_REQUESTS_PER_MINUTE, "rate limited")
                protocol.check(
                    abs(protocol.instant(event["created_at"]).timestamp() - now_ts)
                    < MAX_REQUEST_SKEW_SECONDS,
                    "stale request",
                )
            save(path, {"history": candidate})
            return {"status": status({"history": candidate}), "duplicate": False}
        return {"status": status(record), "duplicate": True}


def serve(agent: str, role: str, queue_dir: Path | None = None) -> None:
    """Read one bounded JSON request from stdin and write one JSON response to stdout."""
    os.umask(0o077)
    try:
        raw = sys.stdin.buffer.readline(MAX_REQUEST_BYTES + 1)
        protocol.check(raw and len(raw) <= MAX_REQUEST_BYTES, "oversized request")
        target_dir = queue_dir or get_queue_dir(Path(__file__).resolve().parent / "queue")
        result = dispatch(target_dir, agent, role, json.loads(raw))
        print(json.dumps({"ok": True, "result": result}))
    except (ValueError, TypeError, KeyError, IndexError, AttributeError):
        print(json.dumps({"ok": False, "error": "Request rejected"}))
        sys.exit(1)


def main() -> None:
    """CLI entry point for single-request stdin/stdout endpoint execution."""
    import argparse

    parser = argparse.ArgumentParser(
        prog="atlas-bridge-endpoint",
        description="Execute one Atlas Bridge RPC request against the local queue.",
    )
    parser.add_argument("agent", choices=protocol.AGENTS, help="Worker agent identifier.")
    parser.add_argument("role", choices=("atlas", "worker"), help="Authenticated caller role.")
    parser.add_argument(
        "--queue-dir",
        type=Path,
        default=None,
        help="Queue root directory (defaults to ATLAS_QUEUE_DIR).",
    )
    args = parser.parse_args()
    serve(args.agent, args.role, args.queue_dir)


if __name__ == "__main__":
    main()
