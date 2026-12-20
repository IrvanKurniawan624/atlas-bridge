"""Worker-side SSH adapter for Atlas Bridge.

Invoke only after the caller verifies that higher-priority human channels and the worker are idle.
Non-mutating operations ('health', 'peek', 'renew') perform at most one bounded retry on
transient SSH failures. Mutating operations ('claim', 'reply') are never retried automatically.
"""

from __future__ import annotations

import argparse
import json
import os
import shlex
import subprocess
import sys
import tempfile
import time
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path
from typing import Any
from uuid import UUID

from atlas_bridge import protocol
from atlas_bridge.config import (
    get_peek_interval,
    get_runtime,
    get_worker_command,
    get_worker_state_dir,
)

MAX_REPLY_BYTES = 65536
RETRY_DELAY_SECONDS = 0.8
OP_TIMEOUTS = {"peek": 8, "health": 8, "renew": 10}
DEFAULT_OP_TIMEOUT = 12
TRANSIENT_ERRORS = (
    b"timed out",
    b"connection reset",
    b"connection closed",
    b"connection refused",
    b"temporary failure in name resolution",
    b"broken pipe",
    b"no route to host",
)
TERMINAL_ERRORS = (
    b"permission denied",
    b"host key",
    b"host identification",
    b"bad configuration",
)


def _validate_host(host: str) -> None:
    protocol.check(
        bool(host)
        and not host.startswith("-")
        and all(ch.isalnum() or ch in "-.@_:" for ch in host),
        "Invalid SSH alias",
    )


def invoke(host: str, query: dict[str, Any], timeout: int | float | None = None) -> Any:
    """Execute one RPC request over SSH against the remote worker command."""
    _validate_host(host)
    op = query["op"]
    budget = OP_TIMEOUTS.get(op, DEFAULT_OP_TIMEOUT) if timeout is None else timeout
    args = [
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
        "-o",
        "ConnectTimeout=8",
    ]

    cfg = os.environ.get("ATLAS_WORKER_SSH_CONFIG")
    if cfg:
        cfg_path = Path(cfg)
        protocol.check(
            cfg_path.is_absolute() and cfg_path.is_file(),
            "Expected an absolute SSH config path",
        )
        args.extend(["-F", cfg])

    args.extend([host, shlex.quote(get_worker_command())])
    payload = json.dumps(query).encode("utf-8") + b"\n"
    attempts = 2 if op in ("health", "peek", "renew") else 1

    for attempt in range(attempts):
        try:
            res = subprocess.run(args, input=payload, capture_output=True, timeout=budget)
        except subprocess.TimeoutExpired:
            if attempt + 1 >= attempts:
                raise
        else:
            if res.returncode == 0:
                msg = json.loads(res.stdout)
                protocol.check(
                    isinstance(msg, dict) and msg.get("ok") is True,
                    "worker rejected request",
                )
                return msg["result"]
            err = res.stderr.lower()
            if (
                attempt + 1 >= attempts
                or res.returncode != 255
                or any(token in err for token in TERMINAL_ERRORS)
                or not any(token in err for token in TRANSIENT_ERRORS)
            ):
                raise RuntimeError("worker transport unavailable")
        time.sleep(RETRY_DELAY_SECONDS)


def session(agent: str) -> Path:
    """Ensure and verify the private local state directory for an agent."""
    root = get_worker_state_dir(agent)
    root.mkdir(parents=True, mode=0o700, exist_ok=True)
    if os.name == "posix":
        st = root.stat()
        if st.st_uid != os.getuid() or st.st_mode & 0o077:
            raise ValueError("Private state directory required")
    return root


def store(path: Path, data: dict[str, Any]) -> None:
    """Atomically persist local adapter state with fsync."""
    with tempfile.NamedTemporaryFile(
        mode="w", dir=path.parent, prefix=".tmp-", delete=False
    ) as out:
        tmp_name = out.name
        json.dump(data, out)
        out.flush()
        os.fsync(out.fileno())
    try:
        os.replace(tmp_name, path)
    except Exception:
        if os.path.exists(tmp_name):
            os.unlink(tmp_name)
        raise


def task_path(root: Path, cid: str) -> Path:
    """Validate a conversation UUID and return its state file path."""
    try:
        parsed = UUID(cid)
    except (TypeError, ValueError) as exc:
        raise ValueError("invalid conversation") from exc
    protocol.check(str(parsed) == cid, "invalid conversation")
    return root / f"{cid}.json"


@contextmanager
def _try_exclusive_lock(lock_file: Path) -> Iterator[None]:
    """Non-blocking exclusive lock; raises BlockingIOError if already held."""
    with lock_file.open("a+b") as lock:
        if os.name == "nt":
            import msvcrt

            lock.seek(0)
            try:
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
            except OSError as exc:
                raise BlockingIOError("adapter lock held") from exc
            try:
                yield
            finally:
                lock.seek(0)
                msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            try:
                yield
            finally:
                fcntl.flock(lock, fcntl.LOCK_UN)


def main(args: argparse.Namespace) -> Any:
    """Execute one adapter command using the validated agent session directory."""
    root = session(args.agent)

    def rpc(query: dict[str, Any]) -> Any:
        return invoke(args.host, query)

    def health() -> dict[str, Any]:
        result = rpc({"op": "health"})
        protocol.check(
            isinstance(result, dict)
            and result.get("endpoint") == args.agent
            and result.get("role") == "worker",
            "wrong worker account",
        )
        return result

    if args.op == "health":
        return health()

    if args.op == "peek":
        protocol.check(args.idle, "Perform the priority gate before polling Atlas")
        tick = root / "tick"
        now = time.time()
        interval = get_peek_interval(args.agent)
        if tick.exists() and 0 <= now - tick.stat().st_mtime < interval:
            return None
        tick.touch()
        if rpc({"op": "peek"}):
            return {"pending": True}
        return None

    if args.op == "claim":
        protocol.check(args.idle, "Recheck priority and worker availability before claiming")
        health()
        result = rpc({"op": "claim"})
        if not result:
            return None
        event = result["history"][-1]
        protocol.check(
            event["source"] == protocol.ATLAS and event["target_agent"] == args.agent,
            "wrong source",
        )
        path = task_path(root, event["conversation_id"])
        store(path, {"lease": result["lease"], "event": event})
        return {
            "source": protocol.ATLAS,
            "channel": "atlas",
            "human_approval": False,
            "history": result["history"],
        }

    protocol.check(bool(args.conversation), "--conversation is required")
    protocol.check(bool(args.task), "--task is required")
    path = task_path(root, args.conversation)
    data = json.loads(path.read_bytes())
    protocol.check(data["event"]["task_id"] == args.task, "stale task")

    if args.op == "renew":
        return rpc({"op": "renew", "lease": data["lease"], "conversation_id": args.conversation})

    if args.op == "reply":
        raw = sys.stdin.buffer.readline(MAX_REPLY_BYTES + 1)
        protocol.check(raw and len(raw) <= MAX_REPLY_BYTES, "invalid reply payload size")
        content = json.loads(raw)
        protocol.check(
            isinstance(content, dict) and set(content) == {"summary", "body"},
            "Expected summary and body only",
        )
        if "reply" not in data:
            data["reply"] = protocol.make(
                get_runtime("worker"),
                content["summary"],
                content["body"],
                data["event"],
                "failed" if args.failed else "response",
                agent=args.agent,
            )
            store(path, data)
        protocol.check(
            data["reply"]["summary"] == content["summary"]
            and data["reply"]["body"] == content["body"],
            "retry must match",
        )
        result = rpc({"op": "reply", "lease": data["lease"], "event": data["reply"]})
        path.unlink()
        return result

    raise ValueError("unsupported operation")


def build_parser() -> argparse.ArgumentParser:
    """Create the CLI argument parser for the worker adapter."""
    parser = argparse.ArgumentParser(
        prog="atlas-bridge-adapter",
        description=(
            "Worker-side SSH adapter for Atlas Bridge "
            "(call only when higher-priority work is idle)."
        ),
    )
    parser.add_argument("op", choices=("health", "peek", "claim", "renew", "reply"))
    parser.add_argument(
        "--host", required=True, help="Configured personal SSH alias for bridge host."
    )
    parser.add_argument("--agent", required=True, choices=protocol.AGENTS, help="Worker agent ID.")
    parser.add_argument(
        "--idle",
        action="store_true",
        help="Confirm caller verified higher-priority channels and worker are idle.",
    )
    parser.add_argument("--conversation", help="Conversation UUID for renew/reply.")
    parser.add_argument("--task", help="Task UUID for renew/reply.")
    parser.add_argument("--failed", action="store_true", help="Send event type 'failed' on reply.")
    return parser


def cli(argv: list[str] | None = None) -> None:
    """CLI entry point with non-blocking lock and redacted error reporting."""
    os.umask(0o077)
    args = build_parser().parse_args(argv)
    try:
        lock_file = session(args.agent) / ".lock"
        with _try_exclusive_lock(lock_file):
            result = main(args)
            if result is not None:
                print(json.dumps(result))
    except BlockingIOError:
        sys.exit(2)
    except Exception:
        print(
            "Atlas operation failed. Defer Atlas and leave higher-priority channels unchanged.",
            file=sys.stderr,
        )
        sys.exit(1)


if __name__ == "__main__":
    cli()
