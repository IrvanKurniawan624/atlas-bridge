# MCP controller

For native Codex or Claude Code registration, start with [the guided installer](clients.md). This page covers manual setup and individual tools.

Install [the MCP extra](../installation.md). Run `python examples/demo.py mcp` to start the installed server over stdio, check the ten tool names and list synthetic routes. This step does not enroll a key or contact a bridge.

## Connect a client

1. Copy the server entry in [the JSON example](../../config/mcp-client.json.example) into a private client configuration. Point `command` at the absolute path to the virtual environment's Python. Use `-m atlas_bridge.atlas_mcp` as its arguments.
2. Match controller and agent IDs to the bridge. Set the actual SSH target and identity file path. The MCP transport disables SSH config loading, so use a resolvable host and a previously verified host key. Omit `ATLAS_VAULT` unless you want to share reference files.
3. For a trusted test configuration, run `atlas-bridge-verify --mode mcp-stdio --config ./test-client.json`. This launches the configured process. Inspect the command and arguments first.
4. Start with `list_agents(probe=false)`. Only probe a configured test host when ready to use SSH. A probe checks transport. A worker must still claim and answer the task.

## One conversation

| Tool | Inputs and result |
| --- | --- |
| `new_request_id` | Save the returned UUID before sending. |
| `send_request` | Pass `agent`, `summary`, `body` and `request_id`. Save the returned `conversation_id`. |
| `check_status`, `wait_for_response`, `read_conversation` | Use the agent and conversation ID. Waiting also accepts `seconds`. |
| `handover` | Continue a response with the conversation ID, new summary and body, and a fresh request ID. |
| `cancel_task` | Supply the agent, conversation ID and current task ID while pending. |
| `list_conversations` | List recent summaries for one agent. |
| `atlas_context` | Read optional [reference files](../configuration.md#optional-reference-files). |

If a send times out, retain the same request ID and payload. Check the existing conversation before retrying. See [transport routes](../deployment/multi-host.md).
