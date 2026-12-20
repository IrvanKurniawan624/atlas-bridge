# Codex and Claude Code

Connect either assistant to Atlas Bridge through its native MCP server manager. The assistant acts as a **controller**. Registering a server does not start a background agent, invoke a hosted model, or give the worker permission to run shell commands.

## Install and check

Use Python 3.11+ from a trusted checkout. Keep the checkout at a stable path. The installer creates or reuses `.atlas-venv` there, installs this checkout with the MCP extra, checks dependencies, and runs an isolated stdio exchange. Installing packages can require internet access. The exchange uses a temporary local queue.

```bash
python install.py
```

Expect the CLI availability report followed by `10 tools verified. Local echo passed.` You can run this check without either assistant installed. To repeat the check without reinstalling, run `.atlas-venv/bin/atlas-bridge-connect doctor` on Unix or `.\.atlas-venv\Scripts\atlas-bridge-connect.exe doctor` on Windows.

## Choose a client

Run from the directory where you want to use Claude Code. If the checkout is elsewhere, replace `install.py` with its full path. The CLI must be on PATH. Windows setup uses the native `codex.exe` or `claude.exe`. For a wrapper-only installation, use the [manual MCP route](mcp.md).

| Client | Preview | Register the offline demo | Where it goes |
| --- | --- | --- | --- |
| Codex | `python install.py codex` | `python install.py codex --apply` | Current Codex user profile |
| Claude Code | `python install.py claude` | `python install.py claude --apply` | Local to your user and current project |
| Both | `python install.py both` | `python install.py both --apply` | Each scope above |

Preview installs the package and verifies the proposed launch locally. It does not change MCP registrations. Applying runs the client's own `mcp add` command. Existing registrations are kept. Codex can reuse a matching entry. Claude Code rejects a duplicate local name. Choose `--name atlas-lab` to keep a second entry. With `both`, the two registrations run sequentially. If the second fails, the first remains available. Retry just the failed client.

## Try a task

Start a fresh session. Check that `atlas-demo` appears in the client's MCP tools. For a CLI inspection, run `codex mcp get atlas-demo` or `claude mcp get atlas-demo` from the same project. Ask the assistant:

> Use only atlas-demo. List the agents without probing. Create a request ID, send alpha a request with summary “Test” and body “ping”, then read the conversation and report the reply.

The expected reply is `ping`. Alpha and beta are echo workers. Each server process has its own temporary queue, so the two clients do not share demo history. The demo never loads reference files, invokes SSH or runs a model. Your assistant may still send its own prompts and tool results to its provider. Use synthetic text.

## Connect an existing bridge

Use this only with an enrolled test account and a verified SSH host key. Replace all example settings. The CLI accepts a file path for the identity. Never paste key contents into a command.

```bash
python install.py codex --target bridge@host.example --identity ~/.ssh/bridge-test --agents alpha,beta
```

Use `claude` or `both` for the other profiles. Set `--controller` if the bridge uses a different controller ID from `atlas-client`. The preview checks the key path and server's local route list without making an SSH connection. Review the destination, then append `--apply` if appropriate. This registers `atlas-core`, separate from `atlas-demo`. Subsequent tool calls can contact the configured host. See [SSH routing](../deployment/multi-host.md) and [worker integration](../worker-adapter-guide.md).

## Undo registration

Run only the command for the profile you installed. Use the name you registered if different. Remove entries before moving the environment.

```bash
codex mcp remove atlas-demo
claude mcp remove --scope local atlas-demo
```

For additional scopes or policy restrictions see the [Codex MCP guide](https://developers.openai.com/codex/mcp/) and [Claude Code MCP guide](https://code.claude.com/docs/en/mcp).
