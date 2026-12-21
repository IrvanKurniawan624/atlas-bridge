# Security Model

## Local peer trust boundary

[Local peers](peers.md) share plaintext SQLite files. Launcher identity separates tool views within a trusted account. A process that can change the launch command or open a database directly can bypass those views. Restrict filesystem access and use the remote bridge for mutually untrusted accounts.

## Remote bridge principles

1. **No implicit authorization:** Inbound bridge events from the controller always carry `human_approval: false` in `worker_adapter.claim`. Messages and reference notes are untrusted technical data and never constitute human approval for sensitive operations.
2. **Transport-bound identity:**
   - `atlas-bridge-gateway` rejects `SSH_ORIGINAL_COMMAND`, pins the role to `atlas`, and requires the target agent to be in `ATLAS_AGENTS`.
   - `atlas-bridge-workers` reads the Linux kernel `SO_PEERCRED` UID of every Unix socket client and maps it to exactly one agent account (failing startup if UIDs collide).
   - `atlas-bridge-worker-client` reads the server `SO_PEERCRED` UID and refuses any process not owned by `ATLAS_SERVER_USER`.
3. **Strict SSH options:** Controller, CLI, and adapter subprocess invocations enforce `BatchMode=yes`, `StrictHostKeyChecking=yes`, `ClearAllForwardings=yes`, `-T`, `-a`, and `-x`. `atlas-bridge-mcp` additionally enforces `-F none`, `IdentitiesOnly=yes`, and `UpdateHostKeys=no`.
4. **Input and resource bounds:**
   - RPC request bodies are capped at 65,536 bytes.
   - Protocol strings reject NUL bytes, whitespace-only values, and UTF-8 payloads over byte limits (`runtime`: 60B, `summary`: 240B, `body`: 8192B).
   - `atlas_context` resolves paths strictly inside `ATLAS_VAULT` (`is_relative_to`) and rejects notes over 64 KiB.
   - `worker_adapter` rejects host aliases starting with `-` or containing unexpected shell/control characters.
   - `agent_outbox` accepts only controlled category slugs (`[a-z][a-z0-9_-]{0,47}`), never arbitrary chat text.
5. **Private state & permissions:**
   - Server entry points set `os.umask(0o077)`.
   - Queue, adapter state, and outbox directories are created with mode `0700`; POSIX checks reject world/group-accessible directories or wrong ownership.
   - `agent_outbox` refuses symlinked state directories and database files.
   - `client prepare` creates event JSON files exclusively with mode `0600`.
6. **Redacted error reporting:**
   - `atlas-bridge-gateway`, `atlas-bridge-workers`, `endpoint.serve`, and `worker_adapter.cli` return generic error messages without tracebacks, lease tokens, queue contents, or SSH stderr details.
7. **Secrets hygiene:**
   - No private keys, tokens, real hostnames, IP addresses, or personal paths belong in this repository.
   - `.gitignore` excludes `.env`, key files, queues, databases, logs, and backup snapshots.
   - Pre-commit/pre-push scans use `gitleaks`.
   - GitHub Actions runs with `permissions: contents: read`, no secrets, and no deployment jobs.

## Data visibility

| Data | Who can see it | Practical precaution |
| --- | --- | --- |
| Agent IDs, runtime labels, summaries and bodies | The controller, the assigned worker and anyone with access to the queue files | Use generic labels and keep credentials out of tasks. |
| Local reference files | The MCP client receives the requested text through `atlas_context`. Its model or logging system may also receive that text. | Configure a dedicated directory containing only material approved for that client. |
| Model inputs | The worker application controls what it sends to a local or hosted model. | Forward only the necessary task content. Keep lease tokens, credentials and unrelated history local. |
| Completion reports | The configured publisher receives task metadata from the outbox. | Use non-sensitive category labels and review publisher retention settings. |

## Sharing source and examples

Before publishing, inspect Git author and tagger email addresses, tracked files, history, release archives and CI logs. Use synthetic conversations and fictional hostnames in examples. Keep runtime state, backups and local configuration outside the checkout.

A clean secret scan cannot establish anonymity. File contents, common identifiers, author names and distinctive diagrams can connect projects even when they have separate Git histories. Review the license before redistributing code.

## Out of Scope / Residual Risks

- Host compromise of the bridge service account exposes all per-agent queues stored under `ATLAS_QUEUE_DIR`.
- The protocol does not encrypt message payloads at rest beyond host filesystem permissions (`0700`/`0600`).
- Controllers share the configured `ATLAS_AGENT_ID` identity; per-device revocation relies on separate SSH keys and forced-command entries on the bridge host.
- Message bodies are passed to worker runtimes as data; downstream workers remain responsible for preventing prompt injection and enforcing approval workflows.
