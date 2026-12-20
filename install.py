"""Install this checkout in a dedicated virtual environment and check local MCP."""

import os
import subprocess
import sys
import venv
from pathlib import Path


def main():
    if sys.version_info < (3, 11):  # noqa: UP036 - check before installing the package
        raise SystemExit("Use Python 3.11 or newer.")
    root = Path(__file__).resolve().parent
    target = root / ".atlas-venv"
    marker = target / ".atlas-installer"
    if "--help" in sys.argv or "-h" in sys.argv:
        print("Usage: python install.py [codex|claude|both] [--apply] [connection options]")
        print("Installs Core with MCP into .atlas-venv and checks an offline exchange.")
        print("Client registrations are previews unless --apply is present.")
        print("See docs/integrations/clients.md for SSH options and removal.")
        return
    if target.is_symlink() or (target.exists() and not marker.is_file()):
        raise SystemExit("Refusing to reuse an unrelated .atlas-venv directory.")
    if not target.exists():
        print("Creating a dedicated Python environment...", flush=True)
        target.mkdir()
        marker.touch()
    python = target / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    if not python.is_file() or not (target / "pyvenv.cfg").is_file():
        venv.create(target, with_pip=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith("ATLAS_")}

    def run(*args):
        result = subprocess.run([str(python), "-I", "-m", *args], env=env)
        if result.returncode:
            raise SystemExit(result.returncode)

    print("Installing Atlas Bridge with MCP support...", flush=True)
    run("pip", "install", "--disable-pip-version-check", "-q", f"{root}[mcp]")
    run("pip", "check")
    run("atlas_bridge.connect", *(sys.argv[1:] or ["doctor"]))


if __name__ == "__main__":
    main()
