# Rust bridge prototype

This unpublished crate implements protocol v1, the queue, both SSH routes,
a controller CLI and Linux worker sockets. Python remains the installed
implementation. The Rust MCP server and worker adapter are still pending.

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

## Verification

From this directory, with stable Rust and Python 3.11+ on PATH, run

```sh
cargo fmt --check
cargo test --locked -- --nocapture
cargo clippy --locked --all-targets -- -D warnings
```

Set `PYTHON` to the interpreter executable if it isn't named `python`.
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
`nobody` for negative checks. Real sshd authentication, host-key handling and
systemd service activation still need isolated deployment tests.

## Open compatibility checks

The Rust parser uses RFC 3339. Python accepts additional ISO 8601 forms,
and the parsers differ on fractional precision and leap seconds. Test those
edges before replacing a reader. Rust also rejects duplicate JSON keys when
deserializing directly into an event.
See the [migration plan](../ROADMAP.md) for the remaining work.
