# Codex, Claude Code and Antigravity

These instructions connect the **controller** with ten MCP tools. For the separate eleven-tool peer inbox, use [local peers](../peers.md).

[Install the Rust commands](../installation.md), then run `atlas-bridge-connect doctor`. It checks CLI availability and runs an isolated echo exchange with the adjacent native MCP server. No assistant needs to be installed for this check.

## Choose a client

Run the preview first. The CLI must be on PATH when applying. On Windows the helper looks for native executables. For Claude Code, work in the directory where you will use the integration.

| Client | Preview | Register the offline demo | Scope |
| --- | --- | --- | --- |
| Codex | `atlas-bridge-connect codex` | `atlas-bridge-connect codex --apply` | User |
| Claude Code | `atlas-bridge-connect claude` | `atlas-bridge-connect claude --apply` | Local project |
| Antigravity | `atlas-bridge-connect agy` | `atlas-bridge-connect agy --apply` | User |

Use `both` for Codex and Claude or `all` for all three. Registration runs sequentially. If one fails, earlier changes remain. The helper checks the AGY list for duplicate names. Choose a separate `--name` when migrating from Python, test it, then retire the old registration after verifying rollback. The optional `--python` flag explicitly selects a legacy interpreter with the MCP extra installed.

## Try a task

Start a fresh session. Check that `atlas-demo` appears in the client's MCP tools. For a CLI inspection, run `codex mcp get atlas-demo`, `agy mcp list` or `claude mcp get atlas-demo` from the same project. Ask the assistant:

> Use only atlas-demo. List the agents without probing. Create a request ID, send alpha a request with summary “Test” and body “ping”, then read the conversation and report the reply.

The expected reply is `ping`. Alpha and beta are echo workers. Each server process has its own temporary queue, so the two clients do not share demo history. The demo never loads reference files, invokes SSH or runs a model. Your assistant may still send its own prompts and tool results to its provider. Use synthetic text.

## Connect an existing bridge

Use this only with an enrolled test account and a verified SSH host key. Replace all example settings. The CLI accepts a file path for the identity. Never paste key contents into a command.

```bash
atlas-bridge-connect codex --target bridge@host.example --identity ~/.ssh/bridge-test --agents alpha,beta
```

Use the client names above for other profiles. Set `--controller` if the bridge uses a different controller ID from `atlas-client`. The preview checks the key path and server's local route list without making an SSH connection. Review the destination, then append `--apply` if appropriate. This registers `atlas-core`, separate from `atlas-demo`. Subsequent tool calls can contact the configured host. See [SSH routing](../deployment/multi-host.md) and [worker integration](../worker-adapter-guide.md).

## Undo registration

Run only the command for the profile you installed. Use the name you registered if different. Remove entries before moving the environment.

```bash
codex mcp remove atlas-demo
agy mcp remove atlas-demo
claude mcp remove --scope local atlas-demo
```

For additional scopes or policy restrictions see the [Codex MCP guide](https://developers.openai.com/codex/mcp/) and [Claude Code MCP guide](https://code.claude.com/docs/en/mcp).
