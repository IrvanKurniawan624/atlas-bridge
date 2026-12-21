# Changelog

All notable changes to Atlas Bridge will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0-beta.2] - 2026-12-21

### Fixed
- Pack Windows release ZIP files (`atlas-bridge.exe`, `LICENSE`, `SHA256SUMS`) at the archive root to match Linux tarballs and prerelease checksum checks in CI.
- Verify extracted archive contents and checksums inside the CI packaging step.
- Prevent local peer `read`, `list_sent`, `list_inbox` and `peek` from creating empty inbox databases or running schema DDL on read-only paths; add the `(recipient, status, updated_at)` inbox index.
- Unify versions across Rust (`0.2.0-beta.2`) and Python PEP 440 metadata (`0.2.0b2` in `VERSION`, `pyproject.toml`, and `atlas_bridge.__version__`), with a CI consistency check, and update `rust/Cargo.toml`'s description.

## [0.2.0-beta.1] - 2026-12-21

This first Rust beta is for isolated testing only. The deprecated Python reference package keeps its own development version.

### Added
- One `atlas-bridge` executable with eleven commands. See the [launcher migration guide](docs/installation.md#migrating-from-separate-rust-executables) before upgrading.
- Native Rust CLI and MCP server with offline verification and setup for Codex, Claude Code and Antigravity.
- Local peer inboxes with SQLite storage, claim leases and idempotent sends.
- Windows and Linux Rust builds in CI. Python remains available for compatibility testing and rollback.
- One-command installation, local diagnostics and native Codex and Claude Code MCP setup with a temporary echo queue.
- MIT licensing, installation and routing guides, runnable examples and Linux socket integration coverage.
- Provider-independent worker adapter with a configurable runtime label, private state directory and SSH settings.
- Optional local context files with configurable paths and a 64 KiB limit per file.
- MCP and CLI controllers, persistent queues, lease recovery and a synthetic end-to-end test.
