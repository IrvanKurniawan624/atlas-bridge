# Rust protocol prototype

This unpublished crate implements protocol v1 and a single-request queue
endpoint. Python remains the installed implementation. No MCP, SSH launcher,
worker authentication or background listener is included in this crate.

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

## Open compatibility checks

The Rust parser uses RFC 3339. Python accepts additional ISO 8601 forms,
and the parsers differ on fractional precision and leap seconds. Test those
edges before replacing a reader. Rust also rejects duplicate JSON keys when
deserializing directly into an event. Test raw transport inputs separately.
See the [migration plan](../ROADMAP.md) for the remaining work.
