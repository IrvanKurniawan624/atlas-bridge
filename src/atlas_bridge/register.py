"""Explicit, dry-run-by-default MCP client registration helper.

Never modifies user configuration unless `--apply` is explicitly passed.
Creates a `.bak` backup before writing any existing file.
"""

from __future__ import annotations

import argparse
import json
import shutil
import sys
import tomllib
from pathlib import Path
from typing import Any


def build_json_entry(
    python_path: str,
    runtime: str,
    env: dict[str, str],
) -> dict[str, Any]:
    """Construct a generic MCP stdio server entry."""
    merged_env = {"ATLAS_RUNTIME": runtime, **env}
    return {
        "command": python_path,
        "args": ["-m", "atlas_bridge.atlas_mcp"],
        "env": merged_env,
    }


def render_toml_block(
    server_name: str,
    python_path: str,
    runtime: str,
    env: dict[str, str],
) -> str:
    """Render a TOML MCP server section."""
    lines = [
        "",
        f"[mcp_servers.{server_name}]",
        f"command = {json.dumps(python_path)}",
        'args = ["-m", "atlas_bridge.atlas_mcp"]',
        "startup_timeout_sec = 30",
        "tool_timeout_sec = 90",
        "",
        f"[mcp_servers.{server_name}.env]",
        f"ATLAS_RUNTIME = {json.dumps(runtime)}",
    ]
    for key, value in sorted(env.items()):
        lines.append(f"{key} = {json.dumps(value)}")
    return "\n".join(lines) + "\n"


def update_toml_config(
    path: Path,
    server_name: str,
    block: str,
    *,
    apply: bool,
) -> bool:
    """Add an MCP server block to a TOML config if absent. Returns True if changed."""
    existing = path.read_text(encoding="utf-8-sig") if path.exists() else ""
    parsed = tomllib.loads(existing) if existing.strip() else {}
    if server_name in parsed.get("mcp_servers", {}):
        return False

    updated = existing + block
    tomllib.loads(updated)  # Validate syntax before touching disk.
    if apply:
        path.parent.mkdir(parents=True, exist_ok=True)
        if path.exists():
            if path.read_text(encoding="utf-8-sig") != existing:
                raise RuntimeError("config changed concurrently")
            shutil.copy2(path, path.with_suffix(path.suffix + ".bak"))
        path.write_text(updated, encoding="utf-8")
    return True


def update_json_config(
    path: Path,
    server_name: str,
    entry: dict[str, Any],
    *,
    apply: bool,
) -> bool:
    """Add an MCP server entry to a JSON config if absent. Returns True if changed."""
    existing = path.read_text(encoding="utf-8-sig") if path.exists() else ""
    conf = json.loads(existing) if existing.strip() else {}
    if not isinstance(conf, dict):
        raise ValueError("JSON configuration root must be an object")
    if server_name in conf.get("mcpServers", {}):
        return False

    conf.setdefault("mcpServers", {})[server_name] = entry
    rendered = json.dumps(conf, indent=2) + "\n"
    if apply:
        path.parent.mkdir(parents=True, exist_ok=True)
        if path.exists():
            if path.read_text(encoding="utf-8-sig") != existing:
                raise RuntimeError("config changed concurrently")
            shutil.copy2(path, path.with_suffix(path.suffix + ".bak"))
        path.write_text(rendered, encoding="utf-8")
    return True


def _parse_env(pairs: list[str]) -> dict[str, str]:
    env: dict[str, str] = {}
    for pair in pairs:
        if "=" not in pair:
            raise ValueError("expected KEY=VALUE for --env")
        key, value = pair.split("=", 1)
        key = key.strip()
        if not key:
            raise ValueError("environment variable name cannot be empty")
        env[key] = value
    return env


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="atlas-bridge-register",
        description="Preview or explicitly register Atlas Bridge in a TOML or JSON MCP config.",
    )
    parser.add_argument("--format", choices=("toml", "json"), required=True, help="Config format.")
    parser.add_argument(
        "--config", type=Path, required=True, help="Target configuration file path."
    )
    parser.add_argument(
        "--server-name",
        default="atlas",
        help="MCP server key name (default: atlas).",
    )
    parser.add_argument(
        "--python",
        default=sys.executable,
        help="Python executable path to invoke `-m atlas_bridge.atlas_mcp`.",
    )
    parser.add_argument("--runtime", default="cli", help="Value for ATLAS_RUNTIME.")
    parser.add_argument(
        "--env",
        action="append",
        default=[],
        metavar="KEY=VALUE",
        help="Additional non-secret environment variable (repeatable).",
    )
    parser.add_argument(
        "--apply",
        action="store_true",
        help="Write the updated configuration (creates a .bak backup). Omit for dry-run.",
    )
    return parser


def main(argv: list[str] | None = None) -> None:
    args = build_parser().parse_args(argv)
    extra_env = _parse_env(args.env)
    if args.format == "toml":
        block = render_toml_block(args.server_name, args.python, args.runtime, extra_env)
        changed = update_toml_config(args.config, args.server_name, block, apply=args.apply)
        action = "updated" if args.apply else "would update"
        print(f"{action}: {args.config}" if changed else f"unchanged: {args.config}")
        if changed and not args.apply:
            print(block.strip())
    else:
        entry = build_json_entry(args.python, args.runtime, extra_env)
        changed = update_json_config(args.config, args.server_name, entry, apply=args.apply)
        action = "updated" if args.apply else "would update"
        print(f"{action}: {args.config}" if changed else f"unchanged: {args.config}")
        if changed and not args.apply:
            print(json.dumps({args.server_name: entry}, indent=2))


if __name__ == "__main__":
    main()
