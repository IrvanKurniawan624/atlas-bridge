"""Private per-agent durable completion outbox.

No network, scheduling, or agent actions occur on import.

`Queue.add` records only terminal completion events with controlled category slugs.
`Queue.flush` invokes the caller's publisher callback with one six-field dict and
requires `True` strictly to mark delivery confirmed. Publishers must deduplicate
by `task_id`, including after a lost acknowledgement.
"""

from __future__ import annotations

import hashlib
import os
import re
import sqlite3
import time
import uuid
from collections.abc import Callable
from contextlib import closing
from pathlib import Path
from typing import Any

from atlas_bridge.config import get_blocked_as_failed_agents, validate_agent_id

VALID_SOURCES = ("atlas", "telegram", "manual", "scheduled")
VALID_STATUSES = ("completed", "failed", "cancelled", "blocked")
CATEGORY_RE = re.compile(r"^[a-z][a-z0-9_-]{0,47}$")
MAX_RUN_ID_LEN = 256
MAX_FUTURE_SKEW_SECONDS = 300
LEASE_SECONDS = 120
MAX_FLUSH_LIMIT = 32


class Queue:
    """SQLite-backed per-agent completion event queue with lease-based retry."""

    def __init__(
        self,
        directory: str | Path,
        agent: str,
        clock: Callable[[], float] = time.time,
        *,
        blocked_as_failed: bool | None = None,
    ) -> None:
        validate_agent_id(agent, "agent ID")
        target_dir = Path(directory)
        target_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        if target_dir.is_symlink() or (
            os.name == "posix"
            and (target_dir.stat().st_uid != os.geteuid() or target_dir.stat().st_mode & 0o077)
        ):
            raise ValueError("use a private local state directory")
        self.path = target_dir / f"{agent}.db"
        if self.path.is_symlink():
            raise ValueError("refusing linked state")
        self.agent = agent
        self.clock = clock
        if blocked_as_failed is None:
            self.blocked_as_failed = agent in get_blocked_as_failed_agents()
        else:
            self.blocked_as_failed = blocked_as_failed

        with closing(self.connect()) as db, db:
            db.execute(
                """CREATE TABLE IF NOT EXISTS reports (
                    task_id TEXT PRIMARY KEY,
                    task TEXT,
                    requested_by TEXT,
                    scope TEXT,
                    status TEXT,
                    ts INTEGER,
                    attempts INTEGER DEFAULT 0,
                    due INTEGER DEFAULT 0,
                    lease TEXT,
                    sent INTEGER
                )"""
            )

    def connect(self) -> sqlite3.Connection:
        """Open a synchronous SQLite connection with a bounded lock timeout."""
        db = sqlite3.connect(self.path, timeout=3)
        db.execute("PRAGMA synchronous=FULL")
        return db

    def add(self, source: str, run_id: str, category: str, status: str, ts: int) -> str:
        """Record a terminal task event idempotently; reject conflicting metadata."""
        if source not in VALID_SOURCES:
            raise ValueError("invalid source")
        if not isinstance(run_id, str) or not run_id.strip() or len(run_id) > MAX_RUN_ID_LEN:
            raise ValueError("missing stable run ID")
        if not isinstance(category, str) or not CATEGORY_RE.fullmatch(category):
            raise ValueError("use a safe category")
        if status not in VALID_STATUSES:
            raise ValueError("terminal outcome required")
        if type(ts) is not int or not 0 < ts <= int(self.clock()) + MAX_FUTURE_SKEW_SECONDS:
            raise ValueError("original Unix completion time required")

        digest = hashlib.sha256(f"{source}\0{run_id}".encode()).hexdigest()[:32]
        task_id = f"{self.agent}-{source}-{digest}"
        rewrite_blocked = status == "blocked" and self.blocked_as_failed
        label = f"{category} (blocked)" if rewrite_blocked else category
        stored_status = "failed" if rewrite_blocked else status
        row = (task_id, label, source, category, stored_status, ts)

        with closing(self.connect()) as db, db:
            db.execute(
                "INSERT OR IGNORE INTO reports(task_id,task,requested_by,scope,status,ts) "
                "VALUES(?,?,?,?,?,?)",
                row,
            )
            prior = db.execute(
                "SELECT task_id,task,requested_by,scope,status,ts FROM reports WHERE task_id=?",
                (task_id,),
            ).fetchone()
            if prior != row:
                raise ValueError("same run ID has conflicting metadata")
        return task_id

    def _claim(self) -> tuple[str, dict[str, Any]] | None:
        now = int(self.clock())
        token = uuid.uuid4().hex
        with closing(self.connect()) as db, db:
            db.row_factory = sqlite3.Row
            db.execute("BEGIN IMMEDIATE")
            row = db.execute(
                "SELECT task_id,task,requested_by,scope,status,ts FROM reports "
                "WHERE sent IS NULL AND due<=? ORDER BY due,ts LIMIT 1",
                (now,),
            ).fetchone()
            if row is None:
                return None
            db.execute(
                "UPDATE reports SET due=?,lease=?,attempts=attempts+1 WHERE task_id=?",
                (now + LEASE_SECONDS, token, row["task_id"]),
            )
            return token, dict(row)

    def flush(self, publish: Callable[[dict[str, Any]], bool], limit: int = 8) -> int:
        """Attempt bounded delivery for due events; return count confirmed sent."""
        sent = 0
        for _ in range(min(MAX_FLUSH_LIMIT, max(0, limit))):
            claim = self._claim()
            if not claim:
                break
            token, event = claim
            task_id = event["task_id"]
            try:
                ok = publish(dict(event)) is True
            except (TimeoutError, OSError):
                ok = False
            now = int(self.clock())
            with closing(self.connect()) as db, db:
                if ok:
                    sent += db.execute(
                        "UPDATE reports SET sent=?, lease=NULL WHERE task_id=? AND lease=?",
                        (now, task_id, token),
                    ).rowcount
                else:
                    db.execute(
                        "UPDATE reports SET lease=NULL,"
                        "due=?+min(900,30*(1<<min(attempts-1,5))) "
                        "WHERE task_id=? AND lease=?",
                        (now, task_id, token),
                    )
        return sent

    def pending(self) -> int:
        """Return number of events not yet confirmed sent."""
        with closing(self.connect()) as db:
            return int(db.execute("SELECT count(*) FROM reports WHERE sent IS NULL").fetchone()[0])
