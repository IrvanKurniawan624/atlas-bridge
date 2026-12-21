# Troubleshooting

| Symptom | First check |
| --- | --- |
| Missing sibling MCP executable | Install all binaries together with `cargo install --locked --path rust --bins`. Check the path of the helper in use. |
| Peer message still queued | Open the recipient session and check `peer_peek`. Verify the same absolute directory and separate launcher identities. |
| CLI missing from PATH | Check `codex --version`, `agy --help` or `claude --version`. Windows registration requires the native executable. |
| Server already exists | Inspect the entry before changing anything. Choose another `--name` for a separate profile. |
| Demo history disappeared | The demo queue lasts for one server process. Use an enrolled bridge for persistent queues. |
| Python cannot import the package | Run `python -m pip show atlas-bridge` using the same interpreter as the example. Install from the checkout root. |
| Missing MCP module | Install `python -m pip install ".[mcp]"` in the environment used by the server command. |
| CLI reports rejection but MCP works | Check the [routing table](deployment/multi-host.md). The CLI needs a fixed agent endpoint. |
| Host key verification fails | Verify the host fingerprint independently and check the launching account's known hosts. Keep strict checking enabled. |
| Worker health reports the wrong account | Compare the SSH login, configured agent IDs and service account owning the socket. Stop before claiming. |
| Request stays pending | Check the worker's priority gate, throttle interval and queue path. Health alone does not run a model. |
| Adapter exits with code 2 | Check argument syntax and whether another invocation is holding the adapter lock. Avoid parallel watchers for one agent. |
| Reply status is uncertain | Read the conversation first. Keep the original task ID and saved reply. Never repeat an external action solely because delivery timed out. |
| Listing fails on a corrupt record | Pause writers, back up private state and inspect the affected file locally. Follow [recovery guidance](operations.md). |

For support, provide the platform, binary revision, Rust version or legacy Python version and a minimal synthetic reproduction. Strip addresses, identities, message contents, leases and keys. Report sensitive concerns [privately](../SECURITY.md).
