# Roadmap

## Rust first

Use the [Rust commands](docs/installation.md) for new installations. The legacy Python runtime is deprecated for new setups. Keep the Python code while CI uses it as a reference, existing clients and service wrappers depend on it, or a supported rollback still needs it.

### Available in this checkout

- One executable per platform with eleven commands and optional compatibility links for older launchers.

- Protocol v1, durable queues, SSH routes, Linux socket activation and worker adapter. See [compatibility decisions](rust/README.md#compatibility-decisions).
- Controller MCP, native [Codex, Claude Code and AGY registration](docs/integrations/clients.md), offline echo, diagnostics, file registration and the completion outbox library.
- [Local peer inboxes](docs/peers.md) with eleven MCP tools, SQLite persistence, claim leases, cancellation and follow-ups. The three-process test exercises the MCP servers with synthetic clients. Real assistant sessions still require explicit setup and polling.

### Remaining migration work

1. Verify clean installs, upgrades and removal with isolated client profiles on Windows and Linux. Test real client-to-client handoffs and longer runs before switching profiles.
2. Replace remaining Python deployment wrappers and port the examples. Establish standalone Rust fixtures for interoperability tests. Keep a tested rollback and document the migration before removing Python.
3. Validate launcher links and service upgrades with the single executable on an isolated host.
4. Explore opt-in wake-up with verified client APIs, file reservations, handover checkpoints and an optional desktop dashboard. Treat peer requests as untrusted and keep explicit human controls.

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
