# Atlas Bridge

Atlas Bridge lets AI agents and automation services exchange tasks and replies across machines. A controller submits a request through MCP or the SSH CLI. A worker claims the task, runs your chosen model or application, and returns a reply. Each worker has its own queue.

The bridge handles delivery, leases and retries. You supply the worker runtime and its permissions. See the [worker integration guide](docs/worker-adapter-guide.md) for the JSON interface.

> **Atlas Bridge** requires Python 3.11 or later. Deployment is manual. See the [operations guide](docs/operations.md).

![Atlas Bridge Architecture](docs/diagrams/architecture.svg)

## Choosing a worker

A worker can be a local model, a hosted AI service or a script. Your application invokes the adapter, reads the claimed task from JSON and sends back a JSON reply. The adapter does not call a model or select a provider. A successful health check confirms transport only. Use a synthetic request to verify that your application can answer.

The bridge records runtime labels and task contents in conversation history. See [what data is visible](docs/security.md#data-visibility) before connecting a provider or sharing examples.

## Key Properties

- **Zero runtime dependencies for the core library** (Python 3.11+ standard library). The optional `mcp` extra installs the FastMCP stdio server.
- **Transport-bound identity:** The bridge derives caller identity and role from the forced SSH command or Linux `SO_PEERCRED` peer UID, never from JSON fields.
- **Bounded, idempotent protocol:** Every conversation uses canonical UUIDs, a 6-turn limit, a 2-hour default expiry, deterministic idempotency keys (`<task_id>:<turn>`), and strict UTF-8 byte caps.
- **Atomic, locked per-agent storage:** One JSON file per conversation protected by an exclusive advisory lock and `fsync` + `os.replace`.
- **Priority-safe worker adapter:** Checks human-channel idle flags and throttle intervals before polling, retries only non-mutating operations once on transient SSH drops, and persists replies locally before transmission.
- **Decoupled completion outbox:** Optional SQLite queue (`PRAGMA synchronous=FULL`) for recording terminal task outcomes with lease-based exponential backoff.

## Prerequisites

- **Python 3.11+** (tested across 3.11–3.14; `tomllib` requires 3.11+).
- **Linux with systemd** for the socket-activated worker server (`atlas_bridge.workers`) and `SO_PEERCRED` socket client (`atlas_bridge.worker_client`).
- **OpenSSH** (`ssh` with `BatchMode=yes`, `StrictHostKeyChecking=yes`, and forced commands on the bridge host) for remote transports.
- Optional: `pip install -e ".[mcp]"` for the MCP stdio server (`atlas_bridge.atlas_mcp`) and both verification modes.

## Quick Start (Isolated Local Verification)

Install into a fresh virtual environment and run the full synthetic suite with zero SSH or live configuration access:

```bash
python -m venv .venv
source .venv/bin/activate   # On Windows: .venv\Scripts\Activate.ps1
pip install -e ".[dev,mcp]"

pytest
atlas-bridge-verify --mode local
```

Expected verification output:

```text
alpha: local lifecycle OK
beta: local lifecycle OK
gamma: local lifecycle OK
delta: local lifecycle OK
```

## Safe Local Example

Use the protocol and dispatcher directly inside a temporary directory (no network, no live files):

```python
import tempfile
from atlas_bridge import endpoint, protocol

with tempfile.TemporaryDirectory() as queue_dir:
    agent = protocol.AGENTS[0]
    req = protocol.make("cli", "Health check", "Synthetic payload", agent=agent)
    queued = endpoint.dispatch(queue_dir, agent, "atlas", {"op": "send", "event": req})
    claim = endpoint.dispatch(queue_dir, agent, "worker", {"op": "claim"})
    reply = protocol.make("worker", "Ack", "Synthetic reply", claim["history"][-1])
    done = endpoint.dispatch(
        queue_dir,
        agent,
        "worker",
        {"op": "reply", "lease": claim["lease"], "event": reply},
    )
    print(queued["status"], done["status"])  # pending response
```

## Configuration

All hostnames, addresses, Unix accounts, agent identifiers, and file paths are configured through environment variables. See [docs/configuration.md](docs/configuration.md) and sanitized examples in [config/atlas-bridge.env.example](config/atlas-bridge.env.example) and [config/mcp-client.json.example](config/mcp-client.json.example).

Core variables:

| Variable | Default | Purpose |
| --- | --- | --- |
| `ATLAS_AGENT_ID` | `atlas-client` | Controller identity recorded in `source` / `target_agent`. |
| `ATLAS_AGENTS` | `alpha,beta,gamma,delta` | Comma-separated unique worker agent IDs. |
| `ATLAS_RUNTIME` | `cli` (MCP), `worker` (adapter) | Label visible in conversation history. |
| `ATLAS_QUEUE_DIR` | `queue/` inside the installed package | Per-agent queue root directory (mode `0700`). |
| `ATLAS_SERVER_USER` | *(required)* | Expected Unix account for worker `SO_PEERCRED` checks. |
| `ATLAS_SSH_TARGET` | *(required)* | Controller SSH target (`user@host` or alias). |
| `ATLAS_SSH_KEY` | `~/.ssh/atlas-bridge/id_ed25519` | Controller SSH identity file path. |
| `ATLAS_VAULT` | *(required for `atlas_context`)* | Local read-only reference notes directory. |

## CLI Entry Points

Installing the package exposes:

- `atlas-bridge-client` — prepare, send, read, list, or wait via SSH alias (`--help` for flags).
- `atlas-bridge-endpoint` — execute one stdin/stdout RPC request against a local queue.
- `atlas-bridge-gateway` — controller-side forced SSH command entry point.
- `atlas-bridge-workers` — systemd socket-activated Linux worker server.
- `atlas-bridge-worker-client` — Linux `AF_UNIX` worker socket client (`deploy/bin/atlas-worker` template).
- `atlas-bridge-adapter` — worker-side SSH adapter (`health`, `peek`, `claim`, `renew`, `reply`).
- `atlas-bridge-mcp` — stdio MCP server exposing 10 coordination tools.
- `atlas-bridge-register` — dry-run-by-default TOML/JSON MCP config helper (requires `--apply` to write).
- `atlas-bridge-verify` — isolated synthetic lifecycle check (`--mode local`).

## Tests and Quality Checks

```bash
ruff format --check src tests
ruff check src tests
pytest
python -m build
```

CI runs these checks on Python 3.11, 3.12, and 3.13 with `permissions: contents: read`, no secrets, and no deployment steps.

## Troubleshooting

- **`ATLAS_SSH_TARGET must be configured` / `ATLAS_SERVER_USER must be configured`:** Export required deployment variables from a private environment file outside the repository.
- **SSH exit code 255 (`BridgeUnavailable`):** Verify connectivity, host-key pinning (`StrictHostKeyChecking=yes`), and device key enrollment. Never disable host-key checks.
- **Timeout on `send`, `claim`, or `reply`:** Do not resend blindly. Check conversation status with `read_conversation` or retry with the exact same `request_id` / saved event file.
- **Corrupt queue entry error:** Inspect the named `<cid>.json` file inside the affected agent directory before moving or repairing it manually.
- **Adapter exits with code `2`:** Another adapter invocation currently holds `.lock`; skip the tick cleanly.

## Documentation

- [Architecture & State Locations](docs/architecture.md)
- [Message Flow Diagram](docs/diagrams/message-flow.svg) ([editable source](docs/diagrams/message-flow.mmd))
- [Architecture Diagram](docs/diagrams/architecture.svg) ([editable source](docs/diagrams/architecture.mmd))
- [Protocol Specification & Guarantees](docs/protocol.md)
- [Configuration Reference & Migration Notes](docs/configuration.md)
- [Worker Adapter Integration Guide](docs/worker-adapter-guide.md)
- [Operations: Deploy, Upgrade, Rollback & Recovery](docs/operations.md)
- [Security Model](docs/security.md)
- [Changelog](CHANGELOG.md)

## License

Copyright (c) 2026 IrvanKurniawan624. All rights reserved. See [LICENSE](LICENSE).
