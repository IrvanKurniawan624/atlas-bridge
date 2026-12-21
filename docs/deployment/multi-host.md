# Multi-host routing

Choose the SSH entry point by client. The MCP and CLI request shapes are different. Routing a CLI alias to the MCP gateway causes a rejected request.

| Sender | Bridge-side forced command | Example stdin |
| --- | --- | --- |
| MCP server | `atlas-bridge-gateway` | `{"agent":"alpha","request":{"op":"list"}}` |
| SSH CLI using alias `atlas-alpha` | `atlas-bridge-endpoint alpha atlas --queue-dir /var/lib/atlas-bridge/queue` | `{"op":"list"}` |
| Worker adapter using alpha's Unix account | `/usr/local/bin/atlas-worker` | `{"op":"peek"}` |

The first two commands run under the bridge service account with the same private queue settings. For the CLI, fix the agent and role in the trusted launcher. Give each alias its own restricted key. Never interpolate caller-supplied arguments into a forced command.

The worker adapter runs on the worker machine. Its SSH connection lands on the bridge host as the matching worker account. The wrapper on that host connects to the local Linux socket. Its trusted launcher sets `ATLAS_SERVER_USER`, `ATLAS_AGENTS` and `ATLAS_SOCKET_NAME`. Keep the bridge queue and service configuration private to the service account.

## Test the routes separately

1. Complete [the host setup](single-host.md) and [SSH restrictions](../operations.md). Verify host keys through a trusted channel.
2. On an enrolled test controller, `atlas-bridge-client alpha list` checks the CLI route. Use the [MCP guide](../integrations/mcp.md) to check the gateway independently.
3. On the worker machine, `atlas-bridge-adapter health --agent alpha --host worker-test` checks the worker route using your configured alias. An endpoint mismatch means you should stop and check the account mapping.
4. Run one synthetic [worker exchange](../worker-adapter-guide.md) before routing actual work.
