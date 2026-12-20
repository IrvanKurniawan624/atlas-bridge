# Installation

Start in the directory containing `pyproject.toml`. Use Python 3.11 or newer. The core package has no runtime dependencies. The installer may download build tools and optional extras.

## Automatic setup with MCP

Run `python install.py` for a dedicated environment, dependency check and offline request/reply test. Follow [client setup](integrations/clients.md) for Codex and Claude Code. For manual control or a core-only install, use the commands below.

## Linux or macOS

```bash
python3 -m venv .venv
source .venv/bin/activate
python -m pip install .
python examples/demo.py echo
```

## Windows PowerShell

You can use the virtual environment directly without changing execution policy.

```powershell
py -3 -m venv .venv
.\.venv\Scripts\python.exe -m pip install .
.\.venv\Scripts\python.exe examples\demo.py echo
```

For the remaining guides, `python` refers to the virtual environment interpreter. Console commands are in its `bin` or `Scripts` directory.

## Choose the components

| Install from this checkout | Includes |
| --- | --- |
| `python -m pip install .` | Protocol, queues, SSH CLI, worker adapter and bridge services |
| `python -m pip install ".[mcp]"` | Also the MCP server and both verification modes |
| `python -m pip install -e ".[dev,mcp]"` | Editable package with testing, formatting and build tools |

The local demos work without a Linux service. Deploying the socket server and its peer-authenticated client requires Linux. For an isolated check after installing the MCP extra, run `atlas-bridge-verify --mode local` in a fresh shell without deployment variables. Expect one lifecycle result per configured agent.
