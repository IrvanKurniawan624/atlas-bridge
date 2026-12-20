# Roadmap

## Available in the development checkout

- [Native MCP registration](docs/integrations/clients.md) for Codex and Claude Code, an offline echo session and a local diagnostic command.

- MCP and per-agent CLI controller routes, persistent queues and lease recovery.
- Linux worker authentication, optional completion reports and six [examples](examples/README.md).

## Rust migration

The Python implementation remains the reference and the default installation.
Develop Rust alongside it in [rust/](rust/README.md) in this repository.
Keep the current wire protocol stable while replacing components. A milestone
is complete only when its acceptance checks pass.

1. **Protocol v1 (in progress).** Build, validate and receive events. Compare
   both implementations offline, including retries, invalid inputs, expiry,
   turn limits and conversation lineage. Resolve timestamp and parsing differences.
2. **Durable queues (in progress).** The experimental Rust endpoint supports
   all nine operations. Mixed Python and Rust tests passed on Windows and
   Linux under WSL with disposable queues, including competing claims, lease
   recovery and cancellation. Isolated Linux checks also covered a full
   tmpfs, process termination during writes, the 1,000-record limit and
   concurrent duplicates. Power-loss recovery still needs filesystem testing.
   Keep the explicit test directory requirement until launcher integration.
3. **Transport and clients (in progress).** The Rust CLI, forced gateway and
   Linux worker sockets passed offline tests with a stand-in for OpenSSH,
   real Unix peer credentials and simulated socket activation. A separate
   Linux rehearsal verified strict SSH health and rejection paths, real
   user-systemd activation, idle restart and lease continuity on rollback.
   The [opt-in load test](rust/README.md#optional-systemd-soak) reproduces
   the worker burst and checks for restarts under a four-task limit. The Rust
   adapter, ten MCP tools and echo demo are implemented. The Python SDK
   verified tool schemas. Test native registration and diagnostics with
   isolated Codex and Claude Code profiles before changing defaults.
4. **Native distribution.** Aim for one executable per platform with CLI
   subcommands. Keep headless use independent of the UI. Test Windows and Linux
   binaries, clean installs, upgrades and rollback. Compare peak memory, idle CPU, latency and sustained
   load against Python. Keep the Python fallback until parity is demonstrated.
5. **Local peers.** Add Antigravity registration and separate inboxes for Codex,
   Claude Code and Antigravity. Prove two-way messaging without SSH. Evaluate
   SQLite for receipts and recovery. Bound storage and automated turns. Treat
   peer requests as untrusted. Enable wake-up only for verified client APIs.
6. **Coordination.** Add file reservations, task checkpoints, handovers and an
   optional read-only desktop dashboard without a hosted website. Test interruption,
   quota exhaustion and human stop requests. Distinguish queued, acknowledged and completed work.

Deployment and publication are separate decisions. Rehearse migration and
rollback on isolated fixtures before switching any existing installation.


## Before the first public release

- Run the CI matrix from a clean checkout and review the generated wheel and source archive.
- Rehearse both SSH routes and multi-user recovery on a disposable Linux host.
- Verify the public security contact and review repository metadata and release assets for personal data.

## Future work

- Exercise hosted and local provider integrations against opt-in test servers.
- Add a compatibility matrix for tested controller clients and worker runtimes.
- Explore queue diagnostics that report counts and age without exposing task contents.

These are planning goals. Only shipped behavior belongs in the [changelog](CHANGELOG.md).
