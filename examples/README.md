# Six ways to try the bridge

Run these from the checkout after [installing](../docs/installation.md). Each invocation starts fresh. The queue demos use the actual protocol and local dispatcher in one process. They bypass SSH and the Linux socket. The MCP demo starts a separate local server.

| Command | What to look for |
| --- | --- |
| `python examples/demo.py echo` | Read the original greeting back from the queue. |
| `python examples/demo.py custom` | A Python function replies with `4 words`. Change `count_words` to try your own function. |
| `python examples/demo.py multi` | Alpha echoes and beta counts the same input in separate queues, sequentially. |
| `python examples/demo.py telegram` | A simulated waiting human defers the task before claim. No bot token or Telegram connection is used. |
| `python examples/demo.py local-llm` | A simulated model returns a fixed answer. [Opt into a local server](../docs/integrations/local-llm.md) for real inference. |
| `python examples/demo.py mcp` | The optional MCP extra lists ten tools and asks for configured routes without probing SSH. |

For the full controller and adapter path with simulated SSH, read [the end-to-end test](../tests/test_e2e_smoke.py).
