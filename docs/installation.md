# Installation

Use stable Rust with edition 2024 support, Cargo and a native C toolchain for bundled SQLite. On Windows use the linker for your Rust target (MSVC Build Tools with the Windows SDK, or MinGW-w64 for GNU). On Ubuntu install `build-essential`. Windows and Linux can run the controller and local peers. The systemd worker socket requires Linux.

## Install the Rust commands

From a trusted checkout root, run the following in a shell where Cargo is available.

```sh
cargo install --locked --path rust --bin atlas-bridge
atlas-bridge connect doctor
atlas-bridge verify --mode local
```

Cargo normally installs into `~/.cargo/bin`. Registration records the absolute path of `atlas-bridge` (`atlas-bridge.exe` on Windows) and passes `mcp` as its first argument. If an old environment is active, check `Get-Command atlas-bridge` in PowerShell or `command -v atlas-bridge` on Linux before applying changes.

## Try a build without installing

```sh
cargo build --locked --manifest-path rust/Cargo.toml --bin atlas-bridge
./rust/target/debug/atlas-bridge connect doctor
```

On Windows run `.\rust\target\debug\atlas-bridge.exe connect doctor`. If you set `CARGO_TARGET_DIR`, use that directory in place of `rust/target`. Avoid registering a disposable build that will disappear during cleanup.

[Connect an assistant](integrations/clients.md) or [test a local handoff](peers.md). No Python interpreter is required for these native commands.

## Migrating from separate Rust executables

Install into a separate directory first with `cargo install --locked --path rust --bin atlas-bridge --root <new-directory>`. Keep the previous installation for rollback. An in-place Cargo upgrade can remove old launchers.

Change `atlas-bridge-peer --self codex ...` to `atlas-bridge peer --self codex ...`. In JSON or TOML, use the new executable path as the command and prepend `peer` or `mcp` to the arguments. See [peer configuration](peers.md) and [controller configuration](integrations/mcp.md).

For callers that require an old name, create a link beside the executable. Use `ln -s atlas-bridge atlas-bridge-mcp` on Linux or `New-Item -ItemType HardLink -Path .\atlas-bridge-mcp.exe -Target .\atlas-bridge.exe` in PowerShell. Links are optional and must be created manually. Recreate hard links after replacing the executable. Review [service migration](operations.md) before changing SSH or systemd launchers.

## Legacy Python

The Python implementation is deprecated for new installations. Keep it for existing clients, rollback, the [Python examples](../examples/README.md) and cross-language tests. There is no scheduled removal date. Installing Rust does not change existing client registrations or systemd units.

Start in the directory containing `pyproject.toml`. Use Python 3.11 or newer. The core package has no runtime dependencies. The installer may download build tools and optional extras.

### Automatic Python setup with MCP

Run `python install.py` for a dedicated environment, dependency check and offline request/reply test. Use `python install.py --help` for legacy client options. For manual control or a core-only install, use the commands below.

### Linux or macOS

```bash
python3 -m venv .venv
source .venv/bin/activate
python -m pip install .
python examples/demo.py echo
```

### Windows PowerShell

You can use the virtual environment directly without changing execution policy.

```powershell
py -3 -m venv .venv
.\.venv\Scripts\python.exe -m pip install .
.\.venv\Scripts\python.exe examples\demo.py echo
```

For the remaining guides, `python` refers to the virtual environment interpreter. Console commands are in its `bin` or `Scripts` directory.

### Choose the components

| Install from this checkout | Includes |
| --- | --- |
| `python -m pip install .` | Protocol, queues, SSH CLI, worker adapter and bridge services |
| `python -m pip install ".[mcp]"` | Also the MCP server and both verification modes |
| `python -m pip install -e ".[dev,mcp]"` | Editable package with testing, formatting and build tools |

The local demos work without a Linux service. Deploying the socket server and its peer-authenticated client requires Linux. For an isolated check after installing the MCP extra, run `atlas-bridge-verify --mode local` in a fresh shell without deployment variables. Expect one lifecycle result per configured agent.
