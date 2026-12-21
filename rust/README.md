# Rust bridge crate

This unpublished crate implements protocol v1, the queue, both SSH routes,
a controller CLI, Linux worker sockets, the worker adapter, a stdio MCP
server, local peer-to-peer SQLite inboxes (`atlas-bridge-peer`), the SQLite
completion outbox (`outbox`) and the `verify`, `register` and `connect`
helpers. [Install all native commands together](../docs/installation.md).
The registration helpers use the adjacent Rust MCP server by default.
Use `--python` only for legacy integrations. The Python implementation
remains available for compatibility tests and rollback. Rust currently
builds separate executables. Single-binary packaging is planned. The Linux socket commands require
Linux.

## Try the queue locally

From `rust/`, use a fresh, private disposable directory. For example, in
PowerShell with the default agent settings and a stable Rust toolchain

```powershell
$queue = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
'{"op":"health"}' | cargo run --locked --quiet --bin atlas-bridge-endpoint -- alpha worker --queue-dir $queue
```

The experimental binary requires an explicit queue path. It reads one JSON
line up to 65,536 bytes and emits one response. The launcher must authenticate
the caller and fix the role, agent, directory and configuration. Anyone able
to run this binary with access to the directory can choose either role.
Keep that directory private and separate from installed queues. The identity
settings are `ATLAS_AGENT_ID` and `ATLAS_AGENTS`.

- Controller role `atlas` supports send, read, list, cancel and health.
- Worker role `worker` supports peek, claim, renew, reply and health.
- Each operation holds the agent's file lock. Writes use a synced temporary
  file and atomic replacement, with directory sync on Unix. The endpoint
  replays stored histories before use. It rejects malformed records and
  unknown record fields. Listings can prune terminal records after 30 days.
- A 120-second lease permits another attempt after worker loss. Deduplicate
  external effects by task ID. Never treat a successful claim as completion.

## Experimental transports

Build from this directory with `cargo build --locked --bins`. To try a local
prepare without sending anything, use a private working directory and a new
file name. For example, in PowerShell after creating the temporary queue above

```powershell
$event = Join-Path $queue 'request.json'
cargo run --locked --quiet --bin atlas-bridge-client -- alpha prepare --event $event --runtime cli --summary Test --body Hello
```

The event file contains plaintext. Preparation creates it exclusively with
mode 0600 on Unix. On Windows it inherits directory permissions. Keep the
file for retries if delivery is uncertain. Preparing with `--conversation`
reads remote history first. The other operations are `send`, `read`, `list`
and `wait` (0–300 seconds, plus the final SSH request).

| Component | Behavior |
| --- | --- |
| Controller alias route | Uses `ATLAS_SSH_ALIAS_PREFIX` (default `atlas-`) or `--ssh-prefix` plus the agent ID. Each SSH alias needs a forced endpoint with a fixed agent and controller role. |
| Controller gateway route | `--gateway` uses `ATLAS_SSH_TARGET` and `ATLAS_SSH_KEY` (default `~/.ssh/atlas-bridge/id_ed25519`). Sends a single agent/request envelope. |
| `atlas-bridge-gateway` | Expects a forced command with no arguments, rejects remote commands, and fixes the role to `atlas`. Authentication remains the responsibility of sshd. |
| `atlas-bridge-workers` | Requires Linux socket activation with exactly one listener on descriptor 3. Maps peer UIDs to configured worker accounts. |
| `atlas-bridge-worker-client` | Verifies the server UID against `ATLAS_SERVER_USER` before sending. Accepts `health`, `peek`, `claim` or one JSON request on stdin. |

The gateway and worker server require an absolute `ATLAS_QUEUE_DIR`.
The worker listener and client must agree on `ATLAS_SOCKET_NAME` (default
`atlas-bridge-v1`, without the abstract socket prefix). Use a private directory
and trusted launcher environment. Both SSH routes require existing trusted
host keys. No installer or service files are switched to these binaries.

## MCP and worker adapter

Run `cargo run --locked --bin atlas-bridge-mcp -- --demo` for a private echo
server. An MCP client sends JSON lines on stdin and reads stdout. A demo
process owns its temporary queue and never uses SSH, models or vault files.

Without `--demo`, the ten tools use the controller gateway for remote calls.
Only `atlas_context` reads reference notes, under `ATLAS_VAULT`. Tool schemas
come from [tools.json](src/tools.json) with the configured agents inserted
at startup. The server runs up to 16 concurrent tool calls. Keep the same
request ID for retries. A lost send acknowledgement triggers a read to check
delivery. Cancelling a client call cannot undo a queued write.

The worker-side `atlas-bridge-adapter` accepts `health`, `peek`, `claim`,
`renew` and `reply` with `--host` and `--agent`. Use a trusted SSH alias.
The remote executable defaults to `/usr/local/bin/atlas-worker`. Configure
`ATLAS_WORKER_COMMAND` for a different path. Optional `ATLAS_WORKER_SSH_CONFIG`
must reference an absolute configuration file.

- Before passing `--idle` for peek or claim, check human channels and worker
  availability. A claim never grants human approval.
- Keep `ATLAS_WORKER_STATE_DIR` private. It contains lease tokens and pending
  replies. Exit code 2 indicates local lock contention.
- Renew and reply require `--conversation` and `--task`. Reply takes one JSON
  line containing only `summary` and `body`. Use `--failed` for terminal errors.
  Retry with the same text and failure flag.
- Health, peek and renew may retry once on a transient transport failure.
  Claim and reply require deliberate retries. Unconfirmed replies stay on disk.

## Verification, registration and completion outbox

- `atlas-bridge-verify` runs `--mode local` against a fresh temporary queue
  across all configured agents (send, retry deduplication, read, peek, claim,
  reply, follow-up handover, cancel, list), or `--mode mcp-stdio --config <path>`
  to verify all ten MCP tools over stdio.
- `atlas-bridge-register` previews (by default) or explicitly writes
  (`--apply`, creating a `.bak` backup) TOML or JSON MCP client entries while
  rejecting concurrent modifications.
- `atlas-bridge-connect` previews or registers `atlas-bridge` via the native
  `codex`, `claude` or `agy` CLI (`both` for Codex + Claude, `all` for all
  three), checks existing Codex/Antigravity entries before adding, and
  includes `doctor` for a local stdio self-test.
- [Local peer guide](../docs/peers.md) — `atlas-bridge-peer` provides separate local SQLite inboxes per peer (default
  `codex,claude,agy`) with launcher-bound `--self` identity, explicit absolute
  `--dir`, 120s claim leases, 6-turn and 1,000-conversation caps, idempotent
  UUIDv4 requests and zero SSH or automatic CLI wake-up. Use `mcp` for stdio
  MCP mode or the CLI subcommands (`list`, `send`, `peek`, `claim`, `renew`,
  `reply`, `inbox`, `sent`, `read`, `cancel`). Peer messages are untrusted
  data, never human approval.
- `atlas_bridge_core::outbox::Outbox` ports the SQLite-backed completion
  outbox (`PRAGMA synchronous=FULL`, private directory and symlink checks,
  deterministic SHA-256 task IDs, lease-based retry backoff up to 900s, and
  optional `blocked`-as-`failed` rewriting) with cross-process schema parity
  with Python's `agent_outbox.Queue`.

## Verification

The cross-language tests require the sibling Python source and Python 3.11+. From this directory, run

```sh
cargo fmt --check
cargo test --locked -- --nocapture
cargo clippy --locked --all-targets -- -D warnings
```

Set `PYTHON` to the interpreter executable if it isn't named `python`.
Install the Python MCP extra for the SDK schema comparison. Linux tests use
a temporary SSH stand-in for a complete MCP-to-adapter exchange.
The integration test uses the sibling Python source and synthetic events only.
It checks a Rust conversation in Python and compares Python's acceptance,
retry and rejection decisions with Rust. Errors are compared by outcome,
independent of wording. Queue tests mix Python and Rust operations in fresh
temporary directories and exercise cross-process lock contention, lease
expiry, stale tokens, cancellation, retention, rate limits and record damage.
The recovery tests simulate abandoned writes and expired leases. Power loss
and filesystem-specific durability still need separate testing.

Transport tests use a disposable event file and invoke the gateway directly.
Linux tests replace SSH on the test process's PATH with a local stand-in
and pass a real abstract Unix socket to Rust and Python workers. These tests
require a Unix username accepted as an agent ID and a second account such as
`nobody` for negative checks. The Linux deadline test reads the worker's task count
through /proc. If using a PID namespace, mount its own procfs.

### Optional systemd soak

On a Linux account with a running user manager, run these commands from
the Rust directory. Use the default Cargo target directory or substitute
the absolute path to the worker binary.

```sh
cargo build --locked --release --bin atlas-bridge-workers
python3 -I -B tests/systemd_soak.py target/release/atlas-bridge-workers --seconds 600
```

This starts a transient user socket with a random name and a private queue.
The current Unix account acts as the synthetic worker. The test sends 2,000
health requests from eight threads under a four-task and 128 MiB service
limit. It then polls at up to 20 requests per second and periodically
exchanges synthetic messages with the Python controller. It reports worker
CPU time, sampled RSS in KiB, cgroup peak memory when available, and local
peek latency. The latency includes client and socket overhead. After the
timed run, allow another 48 seconds for idle shutdown and reactivation.
The test stops both temporary units on exit. It never connects to SSH.

For a deployment rehearsal, verify strict host-key checking and forced
command rejection separately. Compare histories in a private queue copy,
then test switching both ways with an active lease. Preserve the existing
socket and queue during rollback. Restoring an outdated queue could discard
work received since the switch.

## Compatibility decisions

- **Timestamps:** Rust validates strict RFC 3339 timestamps (max 35 bytes,
  timezone required) and explicitly rejects leap seconds (`:60`) to match
  Python's `datetime.fromisoformat`. Python-only ISO 8601 forms without seconds
  (`HH:MM+00:00`) or offset colons (`+0000`) are intentionally rejected on the
  wire. Edge cases are covered by `timestamp_edge_cases` in
  [tests/protocol.rs](tests/protocol.rs).
- **Duplicate JSON keys:** `Event::decode` intentionally rejects duplicate JSON
  keys on untrusted wire inputs even where Python's `json.loads` keeps the last
  value.
See the [migration plan](../ROADMAP.md) for the remaining work.
