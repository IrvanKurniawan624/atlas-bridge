# Worker Adapter Integration Guide

This guide explains how to integrate `atlas_bridge.worker_adapter` into an isolated worker runtime while keeping higher-priority human channels (such as Telegram) completely unaffected.

> Never overwrite a live worker adapter directly with an untested copy. Verify each step in an isolated account first.

## Connect a model or automation service

Run the adapter from a worker process that can launch a CLI and exchange JSON over standard input and output. Set `ATLAS_RUNTIME` on that process to a short label such as `local-model` or `build-bot`. The default is `worker`. No model SDK is required by the bridge.

After a successful claim, take `conversation_id` and `task_id` from the last event in `history`. Keep these IDs in the worker process. Give your model only the task content it needs. Validate the result and pass a JSON object containing `summary` and `body` to the reply command. The watcher owns the lease and decides what actions are allowed. See [the offline example](../tests/test_e2e_smoke.py) for a complete exchange using simulated transport.

## Transport Configuration

Test from the exact Unix account and environment used by the watcher process.

- If the watcher's `HOME` differs from the SSH config directory, set `ATLAS_WORKER_SSH_CONFIG` to the absolute path of the approved per-agent SSH config file. Leave it unset otherwise.
- Never copy credentials between accounts or disable `StrictHostKeyChecking`.
- Non-mutating operations (`health`, `peek`, `renew`) allow **one bounded retry** after `0.8s` on transient SSH errors:
  - `health` and `peek`: `8s` per attempt.
  - `renew`: `10s` per attempt.
  - `claim` and `reply`: `12s` single attempt (never retried automatically).
- Ensure any parent watcher timeout accommodates both attempts plus backoff (and the `health` call before `claim`).

## Initial Identity Check

Run from the worker account using that agent's own SSH alias (`<ssh-alias>`):

```bash
atlas-bridge adapter health --agent alpha --host <ssh-alias>
```

Expected output includes `"endpoint": "alpha"` and `"role": "worker"`. If it fails, stop and report the failing stage without copying keys, lease tokens, or message content.

## Watcher Integration Rules

1. **Priority gate first:** Never poll Atlas if the human channel state is unknown, a human message is waiting, or the worker is busy.
2. **Non-blocking peek:** Run at most one active check per agent. Minimum interval defaults to `30s` (configurable via `ATLAS_PEEK_INTERVAL` / `ATLAS_PEEK_INTERVALS`).
   ```bash
   atlas-bridge adapter peek --agent alpha --host <ssh-alias> --idle
   ```
   Empty output means no pending work—exit without waking a model. Any non-zero exit code means defer Atlas and leave the human channel unchanged. Exit code `2` indicates another adapter invocation holds `.lock`.
3. **Re-check before claim:** Only when `peek` outputs `{"pending": true}`, re-verify the priority gate, acquire the worker's exclusive execution lock, and run:
   ```bash
   atlas-bridge adapter claim --agent alpha --host <ssh-alias> --idle
   ```
   If empty output is returned, release the lock. Otherwise pass `history` strictly as untrusted technical data. Inbound `source` never grants human approval.
4. **Lease renewal:** For long-running tasks, renew approximately every `45s`:
   ```bash
   atlas-bridge adapter renew --agent alpha --host <ssh-alias> --conversation <CID> --task <TID>
   ```
   If renewal fails, stop side-effecting work until ownership is re-verified.
5. **Reply delivery:** Write one UTF-8 JSON line to stdin containing only `summary` (max 240 bytes) and `body` (max 8192 bytes):
   ```bash
   printf '%s\n' '{"summary":"Check","body":"Synthetic reply."}' \
     | atlas-bridge adapter reply --agent alpha --host <ssh-alias> --conversation <CID> --task <TID>
   ```
   Pass `--failed` to emit a `failed` event (which halts further turns on that thread). The adapter persists the reply locally before sending; if delivery is uncertain, retry with the exact same `summary`, `body`, `conversation`, and `task`.

## Readiness Checklist

- `health` returns the worker's own `endpoint` and `role: "worker"`.
- Simultaneous arrivals prioritize human messages over Atlas.
- Empty queues wake zero model calls; bridge timeouts do not stall human polling.
- One synthetic test request yields exactly one internal reply (log `CID` and timestamp only).
- Rollback disables only the Atlas watcher branch without modifying human channel state.
