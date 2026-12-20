"""Atlas Bridge protocol v1.

Transport layers must authenticate the sender independently of event JSON fields.
All validation raises ValueError with concise, non-sensitive messages.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone
from typing import Any
from uuid import UUID, uuid4

from atlas_bridge.config import get_agents, get_controller_id

PROTOCOL_VERSION = 1
MAX_TURNS = 6
DEFAULT_EXPIRY_HOURS = 2
MAX_EXPIRY_HOURS = 24
MAX_CLOCK_SKEW_SECONDS = 30
MAX_RUNTIME_BYTES = 60
MAX_SUMMARY_BYTES = 240
MAX_BODY_BYTES = 8192

ATLAS: str = get_controller_id()
AGENTS: tuple[str, ...] = get_agents()
FIELDS: frozenset[str] = frozenset(
    (
        "version",
        "event_id",
        "task_id",
        "conversation_id",
        "parent_task_id",
        "source",
        "target_agent",
        "runtime",
        "type",
        "turn",
        "max_turns",
        "created_at",
        "expires_at",
        "idempotency_key",
        "summary",
        "body",
    )
)


def check(ok: Any, message: str) -> None:
    """Raise ValueError when a protocol invariant is violated."""
    if not ok:
        raise ValueError(message)


def utc() -> datetime:
    """Return current UTC timestamp truncated to whole seconds."""
    return datetime.now(timezone.utc).replace(microsecond=0)  # noqa: UP017


def instant(value: Any) -> datetime:
    """Parse a timezone-aware ISO-8601 timestamp up to 35 characters."""
    check(isinstance(value, str) and len(value) <= 35, "invalid timestamp")
    try:
        parsed = datetime.fromisoformat(value)
    except ValueError as exc:
        raise ValueError("invalid timestamp") from exc
    check(parsed.tzinfo is not None, "timezone required")
    return parsed


def _check_uuid(value: Any) -> None:
    check(isinstance(value, str), "invalid identifier")
    try:
        parsed = UUID(value)
    except ValueError as exc:
        raise ValueError("invalid identifier") from exc
    check(str(parsed) == value, "invalid identifier")


def validate(
    event: dict[str, Any],
    sender: str,
    now: datetime | None = None,
    *,
    controller: str | None = None,
    agents: tuple[str, ...] | None = None,
) -> dict[str, Any]:
    """Validate an event against the protocol schema and authenticated sender."""
    now = now or utc()
    ctrl = ATLAS if controller is None else controller
    peers = AGENTS if agents is None else agents

    check(isinstance(event, dict) and set(event) == FIELDS, "wrong fields")
    check(
        type(event["version"]) is int and event["version"] == PROTOCOL_VERSION,
        "unsupported version",
    )

    for field in ("event_id", "task_id", "conversation_id", "parent_task_id"):
        if field == "parent_task_id" and event[field] is None:
            continue
        _check_uuid(event[field])

    check(event["source"] == sender and sender in (ctrl, *peers), "sender mismatch")
    check(
        event["target_agent"] in peers if sender == ctrl else event["target_agent"] == ctrl,
        "wrong target",
    )

    allowed = ("request", "handover") if sender == ctrl else ("response", "failed")
    check(event["type"] in allowed, "unsupported event")

    check(
        type(event["turn"]) is int
        and type(event["max_turns"]) is int
        and 1 <= event["turn"] <= event["max_turns"] == MAX_TURNS,
        "turn limit",
    )
    check(event["turn"] % 2 == int(sender == ctrl), "out of sequence")
    check(event["idempotency_key"] == f"{event['task_id']}:{event['turn']}", "invalid retry key")

    start, end = instant(event["created_at"]), instant(event["expires_at"])
    check(
        start <= now + timedelta(seconds=MAX_CLOCK_SKEW_SECONDS)
        and now < end
        and start < end <= start + timedelta(hours=MAX_EXPIRY_HOURS),
        "expired or invalid time",
    )

    for field, cap in (
        ("runtime", MAX_RUNTIME_BYTES),
        ("summary", MAX_SUMMARY_BYTES),
        ("body", MAX_BODY_BYTES),
    ):
        val = event[field]
        check(
            isinstance(val, str)
            and bool(val.strip())
            and len(val.encode("utf-8")) <= cap
            and "\x00" not in val,
            f"invalid {field}",
        )
    return event


def make(
    runtime: str,
    summary: str,
    body: str,
    previous: dict[str, Any] | None = None,
    kind: str | None = None,
    now: datetime | None = None,
    agent: str | None = None,
    *,
    controller: str | None = None,
    agents: tuple[str, ...] | None = None,
) -> dict[str, Any]:
    """Construct and validate the next event in a conversation."""
    now = now or utc()
    ctrl = ATLAS if controller is None else controller
    peers = AGENTS if agents is None else agents
    prev = previous or {}

    if previous is not None:
        validate(prev, prev["source"], now, controller=ctrl, agents=peers)
        check(prev["type"] != "failed", "failed conversation requires review")

    turn = prev.get("turn", 0) + 1
    if previous is not None:
        peer = prev["target_agent"] if prev["source"] == ctrl else prev["source"]
    else:
        peer = agent or peers[0]

    check(agent is None or agent == peer, "cannot change recipient")
    source, target = (ctrl, peer) if turn % 2 else (peer, ctrl)
    task = str(uuid4()) if source == ctrl else prev["task_id"]
    parent = prev.get("task_id") if source == ctrl else prev["parent_task_id"]

    event = {
        "version": PROTOCOL_VERSION,
        "event_id": str(uuid4()),
        "task_id": task,
        "conversation_id": prev.get("conversation_id", str(uuid4())),
        "parent_task_id": parent,
        "source": source,
        "target_agent": target,
        "runtime": runtime,
        "type": kind or ("request" if source == ctrl else "response"),
        "turn": turn,
        "max_turns": MAX_TURNS,
        "created_at": now.isoformat(),
        "expires_at": prev.get(
            "expires_at", (now + timedelta(hours=DEFAULT_EXPIRY_HOURS)).isoformat()
        ),
        "idempotency_key": f"{task}:{turn}",
        "summary": summary,
        "body": body,
    }
    return validate(event, source, now, controller=ctrl, agents=peers)


def receive(
    history: list[dict[str, Any]],
    event: dict[str, Any],
    sender: str,
    now: datetime | None = None,
    *,
    controller: str | None = None,
    agents: tuple[str, ...] | None = None,
) -> bool:
    """Validate and append an event to `history`.

    Caller owns durable storage and locking. Returns False for exact idempotent retries.
    Raises ValueError on conflicting retries, out-of-order turns, or invalid state.
    """
    ctrl = ATLAS if controller is None else controller
    peers = AGENTS if agents is None else agents
    validate(event, sender, now, controller=ctrl, agents=peers)

    for old in history:
        if (
            old["event_id"] == event["event_id"]
            or old["idempotency_key"] == event["idempotency_key"]
        ):
            check(old == event, "conflicting retry")
            return False

    check(event["turn"] == len(history) + 1, "missing or concurrent turn")
    if history:
        prev = history[-1]
        check(prev["type"] != "failed", "conversation stopped")
        check(
            all(event[k] == prev[k] for k in ("conversation_id", "expires_at")),
            "thread mismatch",
        )
        check(
            event["source"] == prev["target_agent"] and event["target_agent"] == prev["source"],
            "wrong agent",
        )
        if sender != ctrl:
            check(
                event["task_id"] == prev["task_id"]
                and event["parent_task_id"] == prev["parent_task_id"],
                "wrong reply",
            )
        else:
            check(
                event["parent_task_id"] == prev["task_id"]
                and all(event["task_id"] != x["task_id"] for x in history),
                "bad follow-up",
            )
    else:
        check(event["parent_task_id"] is None, "missing parent")

    history.append(event.copy())
    return True
