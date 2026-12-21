# Your first exchange

[Install Rust Atlas Bridge](installation.md), then run `atlas-bridge-connect doctor`. It starts an isolated MCP server, checks ten tools and sends a synthetic ping to the echo worker. Look for `10 tools verified. Local echo passed.`

Run `atlas-bridge-verify --mode local` to exercise queue recovery, duplicate sends and replies without a live host. For a conversation you can inspect, follow the [local peer walkthrough](peers.md). To connect an assistant, [preview its registration](integrations/clients.md).

## Legacy Python example

[Install Core](installation.md) and run `python examples/demo.py echo` from the checkout. Open [the example](../examples/demo.py) beside the output and follow `exchange`.

| What you see | What happened | What to try |
| --- | --- | --- |
| `alpha \| pending` | The controller saved a request for alpha. | Run the Telegram simulation to stop before claim. |
| `alpha \| claimed` | The worker received a lease and the conversation history. | Find the last event in `claim["history"]`. |
| `alpha \| response \| Hello from Atlas Bridge` | The worker replied and the controller read the result. | Run `python examples/demo.py custom` to change the reply. |

The temporary queue disappears when the command exits. To try a different input, change the greeting in `protocol.make` inside `exchange`. Keep the body under 8192 UTF-8 bytes.

Next, [connect a controller](integrations/mcp.md), [write a worker](integrations/custom-workers.md) or [explore the deployment layout](deployment/single-host.md).
