"""Generate synthetic v1 decisions and verify Rust's outbound events offline."""

import json
import os
import sys
from datetime import UTC, datetime
from pathlib import Path

for name in list(os.environ):
    if name.startswith("ATLAS_"):
        del os.environ[name]
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))
from atlas_bridge import protocol  # noqa: E402  # Load only after isolating the checkout.

now = datetime(2026, 1, 1, tzinfo=UTC)
config = {"controller": "control", "agents": ("alpha", "beta")}
history = []
for event in json.load(sys.stdin):
    if not protocol.receive(history, event, event["source"], now, **config):
        raise ValueError("unexpected retry")
if len(history) != 6:
    raise ValueError("expected six turns")

cases = []


def case(prior, event, sender=None):
    sender = sender or event.get("source", "control")
    try:
        result = protocol.receive(prior.copy(), event, sender, now, **config)
    except ValueError:
        result = None
    cases.append(dict(history=prior, event=event, sender=sender, expected=result))


thread = []
for turn in range(6):
    event = protocol.make(
        "cli",
        "summary",
        "hello",
        previous=thread[-1] if thread else None,
        kind="handover" if turn == 0 else None,
        now=now,
        **config,
    )
    case(thread.copy(), event)
    thread.append(event)

first, reply, follow = thread[:3]
for field in first:
    case([], {k: v for k, v in first.items() if k != field})
for field, values in {
    "extra": [None],
    "version": [True, 2, 1.0],
    "event_id": ["bad", first["event_id"].replace("-", "")],
    "parent_task_id": [first["task_id"]],
    "turn": [0, True, 2, 7],
    "max_turns": [5, 7],
    "type": ["response", "failed"],
    "target_agent": ["unknown"],
    "idempotency_key": ["wrong"],
    "runtime": ["a" * 60, "a" * 61],
    "summary": ["é" * 120, "é" * 121],
    "body": ["", " ", "\x00", "a" * 8192, "a" * 8193],
    "created_at": [
        "bad",
        "2026-01-01T00:00:00",
        "2026-01-01T00:00:30Z",
        "2026-01-01T00:00:31Z",
        "2026-01-01T01:00:00+01:00",
    ],
    "expires_at": ["2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z", "2026-01-02T00:00:01Z"],
}.items():
    for value in values:
        case([], first | {field: value})
case([], first, "beta")
case([], reply)
case(thread, first)
case(thread, first | {"body": "conflict"})
case([first], reply | {"source": "beta"})
case([first], reply | {"conversation_id": first["task_id"]})
case([first], reply | {"parent_task_id": first["task_id"]})
case([first], reply | {"expires_at": "2026-01-01T01:00:00Z"})
case([first, reply], follow | {"parent_task_id": None})
failed = reply | {"type": "failed"}
case([first], failed)
case([first, failed], follow)
json.dump(cases, sys.stdout)
