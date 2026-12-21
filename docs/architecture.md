# Architecture

Atlas Bridge separates untrusted network edges from per-agent queue storage using two distinct authenticated roles (`atlas` and `worker`). Neither role accepts sender identity from message JSON payloads.

![Atlas Bridge Architecture](diagrams/architecture.svg)

Editable diagram source: [diagrams/architecture.mmd](diagrams/architecture.mmd).

## Rust components

The [local peer service](peers.md) uses SQLite independently of the remote bridge in the diagram. The controller and worker route uses protocol v1 and JSON queue files.

| Entry point | Responsibility |
| --- | --- |
| `atlas-bridge-connect`, `atlas-bridge-register`, `atlas-bridge-verify` | Client setup, configuration and diagnostics |
| `atlas-bridge-mcp`, `atlas-bridge-client` | Controller MCP and command-line requests |
| `atlas-bridge-gateway`, `atlas-bridge-endpoint` | Restricted SSH entry points |
| `atlas-bridge-workers`, `atlas-bridge-worker-client` | Socket activation and authenticated local worker access |
| `atlas-bridge-adapter` | Worker-side claim, lease and reply state |
| `atlas-bridge-peer` | Local CLI and MCP inboxes |

See [Rust command details](../rust/README.md) for deployment flags. The completion outbox is a Rust library module.

## Legacy Python components

| Module | Role | Responsibility |
| --- | --- | --- |
| `atlas_bridge.config` | Shared | Validates and exposes environment-based settings with no import side effects. |
| `atlas_bridge.protocol` | Shared | Enforces event schema, canonical UUIDs, turn alternation, expiry, and UTF-8 size limits. |
| `atlas_bridge.endpoint` | Bridge host | Advisory file locking, atomic JSON persistence, rate/queue limits, leases, and 30-day terminal pruning. |
| `atlas_bridge.gateway` | Bridge host | Forced SSH entry point for controller clients; rejects `SSH_ORIGINAL_COMMAND` and oversized stdin. |
| `atlas_bridge.workers` | Bridge host | Linux systemd socket-activated server mapping caller `SO_PEERCRED` UID to a configured agent. |
| `atlas_bridge.worker_client` | Bridge host | Local `AF_UNIX` client verifying server `SO_PEERCRED` UID against `ATLAS_SERVER_USER`. |
| `atlas_bridge.client` | Controller | CLI for `prepare`, `send`, `read`, `list`, and `wait` over restricted SSH aliases. |
| `atlas_bridge.atlas_mcp` | Controller | FastMCP stdio server exposing 10 tools with non-blocking threaded SSH calls. |
| `atlas_bridge.worker_adapter` | Worker | Idle-gated, throttled SSH worker adapter with bounded transient retries and durable reply state. |
| `atlas_bridge.agent_outbox` | Worker | Standalone SQLite durable completion outbox decoupled from message transport. |
| `atlas_bridge.register` | Operator | Dry-run-by-default TOML/JSON MCP registration helper with `.bak` backups on `--apply`. |
| `atlas_bridge.verify` | Operator | Local synthetic lifecycle verification (`--mode local`) and explicit MCP stdio check. |

## Message Lifecycle

![Atlas Bridge Message Flow](diagrams/message-flow.svg)

Editable diagram source: [diagrams/message-flow.mmd](diagrams/message-flow.mmd).

1. **Enqueue (`send`):** The MCP controller generates a UUIDv4 `request_id`, derives deterministic `conversation_id` and `event_id` values via `uuid5`, and submits turn 1. The CLI instead prepares an event file and sends it through a [fixed agent endpoint](deployment/multi-host.md). Queue acceptance returns `pending` only; it does not mean a worker has read the message.
2. **Idle-gated peek (`peek`):** The worker adapter runs only after its host confirms higher-priority human channels and the worker are idle. A local `tick` file enforces the minimum interval per agent.
3. **Claim (`claim`):** After re-checking priority and verifying worker identity via `health`, the adapter claims the oldest pending conversation. `endpoint.py` assigns a 192-bit random lease token with a 120-second TTL.
4. **Lease renewal (`renew`):** For tasks approaching the lease deadline, the watcher should renew every ~45 seconds. Expired leases return the conversation to `pending` so another claim can recover it.
5. **Reply (`reply`):** The adapter writes the constructed reply JSON to local state before invoking SSH. On success, `endpoint.py` validates the lease, appends turn 2, clears the lease, and the adapter deletes its local state file.
6. **Retrieval (`read` / `wait_for_response`):** Controllers poll safely with bounded waits (up to 45 seconds in MCP, 300 seconds in CLI). The MCP server executes blocking SSH calls on worker threads so one stalled agent does not block others.
7. **Handover & cancellation:** After a `response` turn, controllers may submit a follow-up `handover` event (new `task_id`, same `conversation_id` and `expires_at`). Only `pending`, unclaimed tasks can be cancelled remotely.
8. **Completion outbox (optional):** Terminal outcomes (`completed`, `failed`, `cancelled`, `blocked`) may be queued in `agent_outbox.Queue` and flushed independently with exponential backoff.

## State Locations

| Component | Default Path | Format | Notes |
| --- | --- | --- | --- |
| Bridge queue | `$ATLAS_QUEUE_DIR/<agent>/<conversation_id>.json` | JSON (`0600`) | Atomic temp-file + `fsync` + `os.replace`. Directory mode `0700`. |
| Bridge lock | `$ATLAS_QUEUE_DIR/<agent>/.lock` | Advisory lock | Serializes all operations per agent. |
| Adapter state | `$ATLAS_WORKER_STATE_DIR/<agent>/<conversation_id>.json` | JSON (`0600`) | Stores active lease token, request event, and pending reply payload until confirmed. |
| Adapter throttle | `$ATLAS_WORKER_STATE_DIR/<agent>/tick` | Empty file mtime | Controls minimum `peek` cadence without invoking the bridge. |
| Adapter lock | `$ATLAS_WORKER_STATE_DIR/<agent>/.lock` | Advisory lock | Non-blocking; concurrent calls exit with code `2`. |
| Completion outbox | `<dir>/<agent>.db` | SQLite (`FULL` sync) | Private directory (`0700`); symlink paths rejected. |

## Failure Handling Summary

- **Transient SSH drop on `health`, `peek`, `renew`:** Adapter retries once after 0.8 seconds.
- **Transient SSH drop on `wait_for_response` reads:** MCP server retries once after 1 second when at least 2 seconds remain in the wait budget.
- **Timeout on `send`:** MCP server checks `read_conversation` using the deterministic `conversation_id` before raising an unconfirmed error. Never generates a new `request_id`.
- **Timeout on `claim` or `reply`:** Adapter never retries automatically. For `reply`, the saved local reply payload enforces exact-match retries.
- **Terminal SSH errors (auth, host key, bad config):** Fail immediately without retries.
- **Worker crash holding a lease:** Lease expires after 120 seconds, returning the conversation to `pending`. The old lease token is rejected if the stalled worker later attempts to reply.
- **Corrupt queue file:** `endpoint.py` fails closed with `ValueError("corrupt queue entry: ...")` instead of silently deleting history.
