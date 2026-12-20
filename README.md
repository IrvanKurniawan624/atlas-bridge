# Atlas Bridge

[![Python 3.11+](https://img.shields.io/badge/Python-3.11%2B-3776AB)](docs/installation.md)
[![MIT license](https://img.shields.io/badge/license-MIT-168568)](LICENSE)
[![CI matrix](https://img.shields.io/badge/CI%20matrix-3.11%20%7C%203.12%20%7C%203.13-475569)](.github/workflows/ci.yml)

**Send a task to another machine and pick up the reply later.** Atlas Bridge connects MCP clients and command-line tools to workers you run. Each worker has a private queue. A worker can run a model, call an application, or just count words.

A laptop can hand a prompt to a workstation with a GPU. Two separate workers can review a document and count its words. A bot can defer background tasks while a person is waiting for a reply.

## Five-minute quick start

> **Already using an AI agent?** Try telling it, “Read the README and run the offline demo.” If it asks you to paste the README, congratulations. You’re the bridge.

### Connect Codex or Claude Code

From a trusted checkout with Python 3.11+, run the installer to create a dedicated environment and test a local echo worker. No SSH key or model is needed.

```bash
python install.py
```

To preview a client registration, run `python install.py codex`, `python install.py claude` or `python install.py both`. Add `--apply` to register `atlas-demo`. Codex uses its user profile. Claude Code uses the current project for your user only. See [client setup, a test prompt and removal](docs/integrations/clients.md).

### Try the core without an assistant

From the repository root, use Python 3.11 or later. Installation downloads build tools as needed. The demo itself uses a temporary directory and needs no SSH keys, model, or server.

```bash
python -m venv .venv
source .venv/bin/activate
python -m pip install .
python examples/demo.py echo
```

On Windows, replace the activation line with `.\.venv\Scripts\Activate.ps1`. See [installation](docs/installation.md) for a PowerShell alternative.

```text
alpha | pending
alpha | claimed
alpha | response | Hello from Atlas Bridge
```

Try replacing `echo` with `custom`, `multi`, `telegram` or `local-llm`. All five run offline by default. For a real local MCP session, install the optional extra and run the sixth example.

```bash
python -m pip install ".[mcp]"
python examples/demo.py mcp
```

[Explore the examples](examples/README.md) · [Understand the first exchange](docs/getting-started.md)

## How it works

![MCP sends an envelope through the gateway. CLI goes to a fixed endpoint. Workers claim tasks through a local bridge-host socket.](docs/diagrams/architecture.svg)

1. **Send.** The bridge saves a validated request. A `pending` receipt means the request is queued.
2. **Claim.** An available worker takes a 120-second lease. If it stops renewing, another attempt can claim the task before the conversation expires.
3. **Reply.** The bridge checks the lease and stores the response. The controller can reconnect and read the thread.

[Follow a request through the system](docs/architecture.md) · [View the message sequence](docs/diagrams/message-flow.svg)

## When to use it

Atlas Bridge suits small, self-hosted workloads where workers need separate identities, recoverable state and explicit permission boundaries. The core uses the Python standard library. The deployed bridge uses OpenSSH, Linux and systemd. See [deployment options](docs/deployment/multi-host.md).

Your application owns model access, human priority checks and permission to act. A lease can expire during processing, so use the task ID to deduplicate side effects. Conversations have a six-turn limit and default to a two-hour lifetime. Queue contents are readable by the bridge service account. See [security and data visibility](docs/security.md).

## Documentation

| I want to… | Start here |
| --- | --- |
| Run a first task | [Getting started](docs/getting-started.md) · [Installation](docs/installation.md) |
| Connect an assistant | [Codex and Claude Code](docs/integrations/clients.md) · [MCP](docs/integrations/mcp.md) · [Local models](docs/integrations/local-llm.md) |
| Write a worker | [Custom workers](docs/integrations/custom-workers.md) · [Adapter commands](docs/worker-adapter-guide.md) |
| Deploy the bridge | [Single host](docs/deployment/single-host.md) · [Multiple hosts](docs/deployment/multi-host.md) · [Settings](docs/configuration.md) |
| Understand delivery | [Architecture](docs/architecture.md) · [Protocol](docs/protocol.md) |
| Maintain a deployment | [Operations](docs/operations.md) · [Upgrades and rollback](docs/deployment/upgrade-and-rollback.md) |
| Diagnose an issue | [Troubleshooting](docs/troubleshooting.md) · [FAQ](docs/faq.md) |

## Project

This checkout tracks a development version. See the [roadmap](ROADMAP.md) and [changelog](CHANGELOG.md). Read [contributing](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md) before opening a change. Please [report security issues privately](SECURITY.md).

[MIT](LICENSE) © 2026 IrvanKurniawan624
