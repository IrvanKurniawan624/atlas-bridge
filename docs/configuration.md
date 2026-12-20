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
| `ATLAS_RUNTIME` | No | `cli` | Runtime label recorded in outbound events (adapter default `worker`) (max 60 UTF-8 bytes). |
| `ATLAS_QUEUE_DIR` | No | `./queue` | Root directory for per-agent queues. Keep local and mode `0700`. |
| `ATLAS_SOCKET_NAME` | No | `atlas-bridge-v1` | Abstract `AF_UNIX` socket name matching `ListenStream=@<name>`. |
| `ATLAS_SERVER_USER` | For worker client | *(none)* | Expected Unix account owning the worker server for `SO_PEERCRED` verification. |
| `ATLAS_WORKER_COMMAND` | No | `/usr/local/bin/atlas-worker` | Absolute path (no whitespace) invoked over SSH by `worker_adapter`. |
| `ATLAS_SSH_ALIAS_PREFIX` | No | `atlas-` | Prefix used by `atlas-bridge-client` to form SSH aliases (`<prefix><agent>`). |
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

## Migration Notes from Standalone Bundle

When migrating from the original standalone script layout to this package:

1. **Set explicit environment variables** in a private file (`chmod 600`) outside the repository for the controller identity (`ATLAS_AGENT_ID`), agent list (`ATLAS_AGENTS`), bridge SSH target (`ATLAS_SSH_TARGET`), key path (`ATLAS_SSH_KEY`), reference vault (`ATLAS_VAULT`), and server Unix account (`ATLAS_SERVER_USER`).
2. **Preserve existing queue compatibility:** Point `ATLAS_QUEUE_DIR` at the existing queue directory only during an approved cutover. The on-disk JSON schema and file naming (`<agent>/<conversation_id>.json`) are unchanged.
3. **Update command paths carefully:** Module invocations move from bare scripts (`python atlas_mcp.py`) to `python -m atlas_bridge.atlas_mcp` (or the installed console script `atlas-bridge-mcp`).
4. **Update outbox compatibility option:** If an agent's downstream writer lacks a `blocked` status, pass `blocked_as_failed=True` to `Queue(...)` or include its ID in `ATLAS_OUTBOX_BLOCKED_AS_FAILED_AGENTS`.
5. **Update peek intervals:** Replace hardcoded per-agent throttling with `ATLAS_PEEK_INTERVALS` (for example `alpha:60,beta:30`).
6. **Registration is now opt-in:** `atlas-bridge-register` performs a dry run unless `--apply` is explicitly passed, and always writes a `.bak` backup before editing existing files.
