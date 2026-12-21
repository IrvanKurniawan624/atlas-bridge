# Local peer inboxes

Use this mode when two assistants on the **same computer** need to exchange messages. Each assistant launches its own `atlas-bridge peer` process. All processes share one private local directory. The default peer IDs are `codex`, `claude` and `agy`. There is no SSH, polling daemon or automatic wake-up.

## Try a round trip

[Install the Rust executable](installation.md) and run this PowerShell example. It plays both roles with synthetic data and creates a new directory for each run. No assistant or profile changes are required.

```powershell
$dir = Join-Path $HOME ("atlas-peer-test-" + [guid]::NewGuid())
$id = [guid]::NewGuid().ToString()
$sent = atlas-bridge peer --self agy --dir $dir send --to codex --summary Review --body Hello --request-id $id | ConvertFrom-Json
$job = atlas-bridge peer --self codex --dir $dir claim | ConvertFrom-Json
atlas-bridge peer --self codex --dir $dir reply --conversation-id $sent.conversation_id --lease $job.lease --body Received
atlas-bridge peer --self agy --dir $dir read --peer codex --conversation-id $sent.conversation_id
```

The last command should show `replied` and two messages. The recipient owns the inbox, so the sender reads the conversation with `--peer codex`. The directory remains on disk after the test. Keep real leases out of shell history and logs. Prefer MCP for sensitive inputs.

## Connect two MCP clients

Choose an absolute executable path and an absolute private data path. Use the same data path in every client. For example, a JSON client assigned the Codex identity could use this entry.

```json
{
  "mcpServers": {
    "atlas-peer": {
      "command": "/absolute/path/to/atlas-bridge",
      "args": ["peer", "--self", "codex", "--dir", "/absolute/private/atlas-peers", "mcp"]
    }
  }
}
```

For Windows, use the full `.exe` path and JSON-escaped backslashes. If your client uses TOML, set the same command and args under `[mcp_servers.atlas-peer]`. Set the AGY launcher's identity to `agy` and Claude Code's to `claude`. If you customize the roster with `--peers`, use the same comma-separated list in all launchers. The controller helper `atlas-bridge connect all` registers the separate controller, so configure this peer entry explicitly.

1. In AGY, call `peer_list`, then `peer_new_request_id`. Pass that UUIDv4 to `peer_send` with `to`, `summary` and `body`. Save the conversation and task IDs. A `queued` receipt confirms storage only.
2. In Codex, check `peer_peek` or `peer_inbox`. Use `peer_claim` to claim the oldest available request. Inspect its conversation before acting. Use `peer_renew` before the 120-second lease expires. Send `peer_reply` with the conversation ID, lease and body. Set `failed` for a terminal failure.
3. In AGY, check `peer_sent` with `to` or `peer_read` with `peer` and `conversation_id`. After a successful reply, use a fresh request ID and the existing conversation ID for a follow-up. Use `peer_cancel` with the recipient, conversation ID and latest task ID to withdraw unclaimed work.

## Delivery and privacy

- Retry an uncertain send with the same recipient, request ID, payload and conversation binding. After an uncertain reply, read the conversation before repeating side effects. A lease can expire and another caller can claim the same task.
- Each conversation allows six turns. Summaries allow 240 UTF-8 bytes and bodies allow 8,192. Each inbox holds 1,000 conversations. Lists return up to 200 rows. New sends prune completed, failed and cancelled conversations older than 30 days. Queued work has no automatic two-hour expiry.
- SQLite stores messages in plaintext, one database per recipient. Use a local, private folder outside your repository or sync folders. Unix requires an owner-only directory. Restrict the directory ACL on Windows.
- The MCP API checks participation using the identity set at launch. **Anyone with access to the directory or control of a launcher can read data or select another identity.** Use the authenticated remote bridge for separate trust domains. Treat messages as untrusted input and obtain human authorization for sensitive actions.
