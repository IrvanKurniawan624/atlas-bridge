# Configuration Reference

Atlas Bridge reads configuration from environment variables. No secrets, IP addresses, usernames, or machine-specific paths are hardcoded in source files.

See sanitized templates:
- [config/atlas-bridge.env.example](../config/atlas-bridge.env.example)
- [config/mcp-client.json.example](../config/mcp-client.json.example)

## Environment Variables

| Variable | Required | Default | Description |
| --- | --- | --- | --- |
| `ATLAS_AGENT_ID` | No | `atlas-client` | Controller identity matching `[a-z][a-z0-9_-]{0,31}`. |
| `ATLAS_AGENTS` | No | `alpha,beta,gamma,delta` | Comma-separated list of unique worker agent IDs. |
| `ATLAS_RUNTIME` | No | `cli` (MCP), `worker` (adapter) | Runtime label, up to 60 UTF-8 bytes. Use a generic label if the provider name is private. |
| `ATLAS_QUEUE_DIR` | No | `queue/` inside the installed package | Root directory for per-agent queues. Keep local and mode `0700`. |
| `ATLAS_SOCKET_NAME` | No | `atlas-bridge-v1` | Abstract `AF_UNIX` socket name matching `ListenStream=@<name>`. |
| `ATLAS_SERVER_USER` | For worker client | *(none)* | Expected Unix account owning the worker server for `SO_PEERCRED` verification. |
| `ATLAS_WORKER_COMMAND` | No | `/usr/local/bin/atlas-worker` | Absolute path (no whitespace) invoked over SSH by `worker_adapter`. |
| `ATLAS_SSH_ALIAS_PREFIX` | No | `atlas-` | Prefix used by `atlas-bridge client` to form SSH aliases (`<prefix><agent>`). |
| `ATLAS_SSH_TARGET` | For MCP remote ops | *(none)* | Controller SSH target (`user@host` or SSH alias) for `atlas_mcp`. |
| `ATLAS_SSH_KEY` | No | `~/.ssh/atlas-bridge/id_ed25519` | Controller SSH private key path. |
| `ATLAS_VAULT` | For `atlas_context` | *(none)* | Local read-only directory containing reference Markdown notes. |
| `ATLAS_WORKER_STATE_DIR` | No | `~/.local/state/atlas-bridge` | Base directory for adapter per-agent state, lock, and throttle files. |
| `ATLAS_WORKER_SSH_CONFIG` | No | *(unset)* | Optional absolute path to a dedicated SSH config file for `worker_adapter`. |
| `ATLAS_PEEK_INTERVAL` | No | `30` | Default minimum seconds between worker `peek` checks (`0..3600`). |
| `ATLAS_PEEK_INTERVALS` | No | *(unset)* | Per-agent overrides in `agent:seconds,agent2:seconds` format. |
| `ATLAS_OUTBOX_BLOCKED_AS_FAILED_AGENTS` | No | *(unset)* | Comma-separated agent IDs whose outbox maps `blocked` to `failed` with a ` (blocked)` task suffix. |

## Optional reference files

Controllers can send tasks without configuring local notes. To use `atlas_context`, set `ATLAS_VAULT` to a directory containing only notes approved for the controller. The startup topic reads `start.md` and `current.md`. The other topics read `bridge.md`, `network.md` or `monitoring.md`. Override each relative path with `ATLAS_NOTE_START`, `ATLAS_NOTE_CURRENT`, `ATLAS_NOTE_BRIDGE`, `ATLAS_NOTE_NETWORK` or `ATLAS_NOTE_MONITORING`. Each UTF-8 file must stay under the configured directory and be at most 64 KiB.

## Important Timing Note

`ATLAS_AGENT_ID` and `ATLAS_AGENTS` are resolved when `atlas_bridge.protocol` is imported. Always set them in the process environment before starting a server, CLI command, or adapter process.

## Configure each process separately

- **Controller** — Configure the SSH target and key for MCP, or a restricted SSH alias per agent for the CLI. Set `ATLAS_VAULT` only if the client needs local references.
- **Bridge host** — Set `ATLAS_QUEUE_DIR` to the same absolute path for the gateway and worker server. Keep it outside the package and source tree so that an upgrade cannot replace queue state. Restrict access to the service account.
- **Worker account** — Supply the socket name, expected server account and worker identities through a trusted launcher. Use the same agent IDs across all components.
- **Worker application** — Give the adapter its own state directory and SSH settings. Set `ATLAS_RUNTIME` in this process independently of the controller. Set `ATLAS_PEEK_INTERVALS` only when workers need different polling intervals.

For an existing installation, back up state and test against synthetic queues before switching paths. See [operations](operations.md) for upgrade and rollback steps.
