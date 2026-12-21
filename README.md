# ![Atlas Bridge](docs/atlas-bridge-banner-v2.png)

[![CI](https://github.com/IrvanKurniawan624/atlas-bridge/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/IrvanKurniawan624/atlas-bridge/actions/workflows/ci.yml)
[![Latest beta](https://img.shields.io/badge/beta-v0.2.0--beta.2-d97706)](https://github.com/IrvanKurniawan624/atlas-bridge/releases/tag/v0.2.0-beta.2)
[![Rust](https://img.shields.io/badge/Rust-2024-934a28)](docs/installation.md)
[![MIT license](https://img.shields.io/badge/license-MIT-168568)](LICENSE)

> [!WARNING]
> **Early beta. Do not use Atlas Bridge in production.**
> Start with the offline demo and disposable data. Commands, configuration and stored data formats may change between builds. We have not yet verified production upgrades, rollback or long-running reliability. Keep live queues, real credentials and sensitive conversations out of your test setup.

**Hand work between AI assistants on one computer or send it to a worker on another machine.** One Rust executable includes the CLI and both MCP servers. A sender can close its session and come back later to read the reply.

| Goal | Use | Where work lives |
| --- | --- | --- |
| Pass a task between Codex, Claude Code and Antigravity (AGY) | [Local peers](docs/peers.md) | One SQLite inbox per recipient on this computer |
| Check your client setup without credentials | [Controller demo](docs/integrations/clients.md) | Temporary echo queue per process |
| Reach a worker on another machine | [SSH bridge](rust/README.md#experimental-transports) | A persistent queue on the bridge host |

A successful send means the task is queued. The recipient still needs to check its inbox and claim it. Atlas Bridge does not wake a model automatically.

## Quick start

> **Already using an AI agent?** Try telling it, “Read the README and run the offline demo.” If it asks you to paste the README, congratulations. You’re the bridge.

### Download the latest beta

[**v0.2.0-beta.2 release notes**](https://github.com/IrvanKurniawan624/atlas-bridge/releases/tag/v0.2.0-beta.2) &nbsp; | &nbsp; [Windows x64 (ZIP)](https://github.com/IrvanKurniawan624/atlas-bridge/releases/download/v0.2.0-beta.2/atlas-bridge-windows-x64.zip) &nbsp; | &nbsp; [Linux x64 (tar.gz)](https://github.com/IrvanKurniawan624/atlas-bridge/releases/download/v0.2.0-beta.2/atlas-bridge-linux-x64.tar.gz) &nbsp; | &nbsp; [SHA256SUMS](https://github.com/IrvanKurniawan624/atlas-bridge/releases/download/v0.2.0-beta.2/SHA256SUMS)

Compare the archive's SHA-256 hash with its entry in `SHA256SUMS` before extracting it. Use `Get-FileHash <archive>` in PowerShell or `sha256sum <archive>` on Linux.

From the extracted directory, run `./atlas-bridge --version` and `./atlas-bridge connect doctor`. On Windows use `.\atlas-bridge.exe` in place of `./atlas-bridge`. No Rust or Python installation is needed for the demo. If you used the earlier separate executables, read the [migration guide](docs/installation.md#migrating-from-separate-rust-executables) first.

### Build from source

From a trusted checkout with stable Rust and a C toolchain, run these commands at the repository root. The first build downloads dependencies. The checks run locally without SSH, API keys or Python.

```sh
cargo install --locked --path rust --bin atlas-bridge
atlas-bridge connect doctor
atlas-bridge verify --mode local
```

Look for `10 tools verified. Local echo passed.` and a successful lifecycle check for each configured worker. For setup without installing on PATH, see [installation](docs/installation.md).

Preview controller registration with `atlas-bridge connect codex`, `atlas-bridge connect claude` or `atlas-bridge connect agy`. Add `--apply` only after checking the preview. For direct assistant-to-assistant messaging, follow the [two-peer walkthrough](docs/peers.md).

### Try a CI build

Open a successful [main branch build](https://github.com/IrvanKurniawan624/atlas-bridge/actions/workflows/ci.yml?query=branch%3Amain+event%3Apush) and download the artifact for your OS. Extract the archives and run the two checks above from the extracted directory using `./` before each command. Each bundle includes `SHA256SUMS`. The Linux executable also supports worker sockets. These development builds expire after 14 days.

## How the SSH bridge works

![MCP sends an envelope through the gateway. CLI goes to a fixed endpoint. Workers claim tasks through a local bridge-host socket.](docs/diagrams/architecture.svg)

1. **Send.** The bridge saves a validated request. A `pending` receipt means the request is queued.
2. **Claim.** An available worker takes a 120-second lease. If it stops renewing, another attempt can claim the task before the conversation expires.
3. **Reply.** The bridge checks the lease and stores the response. The controller can reconnect and read the thread.

[Follow a request through the system](docs/architecture.md) · [View the message sequence](docs/diagrams/message-flow.svg)

## When to use it

Atlas Bridge suits small, self-hosted workloads where workers need separate identities, recoverable state and explicit permission boundaries. Use Rust for new installations. The [legacy Python package](docs/installation.md#legacy-python) remains available for existing deployments, examples and compatibility testing. The deployed bridge uses OpenSSH, Linux and systemd. See [deployment options](docs/deployment/multi-host.md).

Your application owns model access, human priority checks and permission to act. A lease can expire during processing, so use the task ID to deduplicate side effects. Remote conversations have a six-turn limit and default to a two-hour lifetime. Queue contents are readable by the bridge service account. See [security and data visibility](docs/security.md).

## Documentation

| I want to… | Start here |
| --- | --- |
| Run a first task | [Getting started](docs/getting-started.md) · [Installation](docs/installation.md) |
| Connect an assistant | [Codex, Claude Code and AGY](docs/integrations/clients.md) · [MCP](docs/integrations/mcp.md) · [Local models](docs/integrations/local-llm.md) |
| Write a worker | [Custom workers](docs/integrations/custom-workers.md) · [Adapter commands](docs/worker-adapter-guide.md) |
| Deploy the bridge | [Single host](docs/deployment/single-host.md) · [Multiple hosts](docs/deployment/multi-host.md) · [Settings](docs/configuration.md) |
| Understand delivery | [Architecture](docs/architecture.md) · [Protocol](docs/protocol.md) |
| Build and test Rust | [Rust crate](rust/README.md) · [Migration roadmap](ROADMAP.md) |
| Maintain a deployment | [Operations](docs/operations.md) · [Upgrades and rollback](docs/deployment/upgrade-and-rollback.md) |
| Diagnose an issue | [Troubleshooting](docs/troubleshooting.md) · [FAQ](docs/faq.md) |

## Project

This checkout tracks a development version. See the [roadmap](ROADMAP.md) and [changelog](CHANGELOG.md). Read [contributing](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md) before opening a change. Please [report security issues privately](SECURITY.md).

[MIT](LICENSE) © 2026 IrvanKurniawan624
