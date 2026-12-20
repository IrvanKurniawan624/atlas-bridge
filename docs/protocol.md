# Protocol Specification (v1)

## Event Schema

Every event is a JSON object with exactly 16 fields (`protocol.FIELDS`). Extra fields (such as `approved`) or missing fields are rejected.

| Field | Type | Constraint |
| --- | --- | --- |
| `version` | `int` | Must equal `1` (booleans rejected). |
| `event_id` | `str` | Canonical lowercase UUID. |
| `task_id` | `str` | Canonical lowercase UUID. New for each controller turn; reused by the worker reply. |
| `conversation_id` | `str` | Canonical lowercase UUID. Fixed for the thread lifetime. |
| `parent_task_id` | `str \| null` | `null` on turn 1; previous controller `task_id` on subsequent turns. |
| `source` | `str` | Must equal the transport-authenticated sender identity. |
| `target_agent` | `str` | Controller sends to a configured worker; worker sends to the controller. |
| `runtime` | `str` | Non-blank UTF-8 string, max 60 bytes, no NUL byte. |
| `type` | `str` | Controller: `request` or `handover`. Worker: `response` or `failed`. |
| `turn` | `int` | Sequential integer `1..6`. Odd turns from controller; even turns from worker. |
| `max_turns` | `int` | Fixed at `6`. |
| `created_at` | `str` | Timezone-aware ISO-8601 string (max 35 chars). |
| `expires_at` | `str` | Timezone-aware ISO-8601 string; default `created_at + 2h`, max `created_at + 24h`. |
| `idempotency_key` | `str` | Exact format `<task_id>:<turn>`. |
| `summary` | `str` | Non-blank UTF-8 string, max 240 bytes, no NUL byte. |
| `body` | `str` | Non-blank UTF-8 string, max 8192 bytes, no NUL byte. |

## RPC Operations by Role

Request envelope size is capped at 65,536 bytes (`endpoint.MAX_REQUEST_BYTES`).

| Operation | Role `atlas` | Role `worker` | Notes |
| --- | --- | --- | --- |
| `health` | Yes | Yes | Returns `{endpoint, role, version}`. Does not touch queue files. |
| `send` | Yes | No | Validates schema, limits, and skew; returns `{status, duplicate}`. |
| `read` | Yes | No | Returns `{status, history}` for an existing conversation UUID. |
| `list` | Yes | No | Returns up to 50 most recent `{conversation_id, status, summary}` entries. |
| `cancel` | Yes | No | Marks a `pending`, unclaimed task cancelled. Idempotent on already cancelled task. |
| `peek` | No | Yes | Returns `true` if any `pending` conversation exists, else `false`. |
| `claim` | No | Yes | Leases the oldest `pending` conversation for 120 seconds, or returns `null`. |
| `renew` | No | Yes | Extends an active matching lease by 120 seconds. |
| `reply` | No | Yes | Validates event and lease (or exact duplicate reply), appends turn, clears lease. |

## Queue Limits & Retention

- Maximum conversations per agent: `1000`
- Maximum active (`pending` + `claimed`) conversations per agent: `20`
- Maximum controller requests per rolling 60 seconds per agent: `10`
- Maximum `created_at` skew on `send`: `90` seconds relative to bridge wall clock (and `<= 30` seconds ahead in `protocol.validate`)
- Terminal history pruning: entries not in `pending` or `claimed` with `mtime` older than `30` days are deleted during `list`, `peek`, `claim`, and fresh `send` scans.

## Verified Guarantees vs. Limitations

### Guaranteed (covered by tests)
- Exact replay of an already stored event returns `duplicate: True` without adding a second turn.
- Conflicting replay (same `event_id` or `idempotency_key` with different fields) is rejected.
- Concurrent `claim` calls under file locking produce exactly one winner.
- Stale lease tokens cannot renew or reply after lease expiration and reclaim.
- Cross-agent isolation prevents reading, cancelling, or replying to another agent's queue.
- Oversized payloads, non-canonical UUIDs, naive timestamps, extra fields (including `approved`), and `failed`-thread continuations are rejected.

### Known Limitations & Unverified Behavior
- **No remote cancellation of `claimed` tasks:** Once a worker holds a lease, `cancel` is rejected.
- **No push notifications:** Controllers must poll (`wait_for_response` / `client wait`).
- **Clock dependency:** `endpoint.status` mixes UTC ISO-8601 comparison (`expires_at`) with wall-clock epoch time (`until`); large backward clock jumps can affect lease lifetimes.
- **Single-host filesystem queue:** Locking relies on local advisory locks (`flock` / `msvcrt.locking`). Do not place `ATLAS_QUEUE_DIR` on NFS or synced folders.
- **Duplicate `reply` probe behavior:** Exact duplicate replies validate the event schema and sender, then succeed without a lease so lost reply ACKs can reconcile cleanly after the lease is cleared.
- **Linux-only socket activation:** `workers.py` and `worker_client.py` depend on Linux abstract `AF_UNIX` sockets and `SO_PEERCRED`; automated tests on Windows validate transport logic via mocks and local dispatch only.
- **No end-to-end live worker guarantee:** A `health` check verifies bridge transport only (`worker_runtime: "unverified"`). Live worker responses must be verified separately in the target runtime.
