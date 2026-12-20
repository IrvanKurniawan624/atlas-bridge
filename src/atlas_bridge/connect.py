"""Preview or register a stdio server using each assistant's own MCP CLI."""

from __future__ import annotations

import argparse
import asyncio
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

from atlas_bridge.config import validate_agent_id
from atlas_bridge.verify import check_tools


@dataclass(frozen=True)
class Server:
    client: str
    name: str
    env: dict[str, str]
    demo: bool

    @property
    def args(self) -> list[str]:
        flags = ["--demo"] if self.demo else []
        return ["-I", "-m", "atlas_bridge.atlas_mcp", *flags]

    def command(self, executable: str) -> list[str]:
        cmd = [executable, "mcp", "add"]
        if self.client == "claude":
            cmd += ["--scope", "local", "--transport", "stdio"]
        cmd.append(self.name)
        for key, value in self.env.items():
            cmd.extend(["--env", f"{key}={value}"])
        return [*cmd, "--", sys.executable, *self.args]

    def removal(self) -> str:
        scope = "--scope local " if self.client == "claude" else ""
        return f"{self.client} mcp remove {scope}{self.name}"


def plan(args: argparse.Namespace) -> list[Server]:
    demo = args.target is None
    if demo and any((args.identity, args.agents, args.controller)):
        raise ValueError("Provide --target, --identity and --agents together for SSH.")
    env = {"ATLAS_AGENT_ID": "atlas-client", "ATLAS_AGENTS": "alpha,beta"}
    if not demo:
        if not args.identity or not args.agents:
            raise ValueError("SSH requires --target, --identity and --agents.")
        if not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_.@-]*", args.target):
            raise ValueError("Invalid SSH target.")
        key = args.identity.expanduser().absolute()
        if not key.is_file() or any(c in str(key) for c in "\n\r"):
            raise ValueError("The SSH identity path must point to an existing file.")
        controller = validate_agent_id(args.controller or "atlas-client")
        agents = [validate_agent_id(x.strip()) for x in args.agents.split(",")]
        if len(set(agents)) != len(agents) or controller in agents:
            raise ValueError("Use distinct worker and controller IDs.")
        env.update(
            ATLAS_AGENT_ID=controller,
            ATLAS_AGENTS=",".join(agents),
            ATLAS_SSH_KEY=str(key),
            ATLAS_SSH_TARGET=args.target,
        )
    name = args.name or ("atlas-demo" if demo else "atlas-core")
    if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}", name):
        raise ValueError("Use a server name of up to 64 letters, digits, hyphens or underscores.")
    clients = ["codex", "claude"] if args.client == "both" else [args.client]
    return [
        Server(c, name, {**env, "ATLAS_RUNTIME": c if c == "codex" else "claude-code"}, demo)
        for c in clients
    ]


def executable(client: str) -> str | None:
    # Avoid passing user arguments to batch-file wrappers on Windows.
    return shutil.which(client + ".exe" if os.name == "nt" else client)


def native_run(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=30,
    )


def register(server: Server, path: str) -> None:
    if server.client == "codex":
        # Codex add can replace an entry. Never proceed on an ambiguous lookup.
        result = native_run([path, "mcp", "get", server.name, "--json"])
        if result.returncode == 0:
            previous = json.loads(result.stdout)
            transport = previous.get("transport", {})
            if (
                previous.get("enabled") is True
                and transport.get("type") == "stdio"
                and transport.get("command") == sys.executable
                and transport.get("args") == server.args
                and transport.get("env") == server.env
            ):
                print(f"Codex already has matching {server.name}. No changes.")
                return
            raise ValueError(f"Codex already has {server.name}. Choose another --name.")
        if (
            result.returncode != 1
            or f"No MCP server named '{server.name}' found." not in result.stderr
        ):
            raise ValueError("Could not verify Codex registration. Check codex mcp list.")
    # Claude Code's local add rejects duplicate names without probing existing servers.
    result = native_run(server.command(path))
    if result.returncode:
        raise ValueError(
            f"{server.client} did not add {server.name}. Check for duplicates and permissions."
        )
    print(f"Added {server.name} to {server.client}. To remove: {server.removal()}")


async def check_server(server: Server) -> None:
    from mcp import ClientSession
    from mcp.client.stdio import StdioServerParameters, stdio_client

    config = StdioServerParameters(command=sys.executable, args=server.args, env=server.env)
    async with (
        asyncio.timeout(40),
        stdio_client(config) as streams,
        ClientSession(*streams) as session,
    ):
        await session.initialize()
        check_tools([tool.name for tool in (await session.list_tools()).tools])

        async def invoke(name, **args):
            result = await session.call_tool(name, args)
            if result.isError:
                raise ValueError(f"Local MCP check failed at {name}.")
            return result.content[0].text

        agents = server.env["ATLAS_AGENTS"].split(",")
        routes = json.loads(await invoke("list_agents", probe=False))
        if list(routes) != agents:
            raise ValueError("Unexpected controller routes.")
        if server.demo:
            uid = await invoke("new_request_id")
            request = json.loads(
                await invoke(
                    "send_request", agent=agents[0], summary="Demo", body="ping", request_id=uid
                )
            )
            row = json.loads(
                await invoke(
                    "read_conversation", agent=agents[0], conversation_id=request["conversation_id"]
                )
            )
            if (
                row["status"] != "response"
                or row["history"][-1]["body"] != "ping"
                or row["history"][0]["runtime"] != server.env["ATLAS_RUNTIME"]
            ):
                raise ValueError("Unexpected local echo response.")
    print(
        "10 tools verified. "
        + (
            "Local echo passed."
            if server.demo
            else "Routes verified locally. SSH was not contacted."
        )
    )


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("client", choices=["codex", "claude", "both", "doctor"])
    parser.add_argument("--name", help="Server name (default atlas-demo or atlas-core)")
    parser.add_argument("--target", help="Opt into an enrolled SSH bridge, e.g. user@host")
    parser.add_argument("--identity", type=Path, help="Existing SSH key file path")
    parser.add_argument("--agents", help="Comma-separated worker account names")
    parser.add_argument("--controller", help="Controller identity on the SSH bridge")
    parser.add_argument(
        "--apply", action="store_true", help="Register using the native CLI after local checks"
    )
    args = parser.parse_args(argv)
    if not importlib.util.find_spec("mcp"):
        parser.error("Install the MCP extra first with python -m pip install '.[mcp]'.")
    try:
        if args.client == "doctor":
            if any(v for k, v in vars(args).items() if k != "client"):
                parser.error("doctor takes no connection options")
            for client in ("codex", "claude"):
                print(f"{client}: {'available' if executable(client) else 'CLI not found'}")
            args.client = "codex"
            asyncio.run(check_server(plan(args)[0]))
            return
        servers = plan(args)
        paths = {s.client: executable(s.client) for s in servers}
        for s in servers:
            scope = (
                "Codex user profile"
                if s.client == "codex"
                else f"Claude Code local project {Path.cwd()}"
            )
            print(
                f"{scope} | {s.name} | {'offline demo' if s.demo else 'SSH ' + args.target}"
                f" | {s.env['ATLAS_AGENTS']}"
            )
            asyncio.run(check_server(s))
        missing = [client for client, path in paths.items() if not path]
        if missing:
            print("CLI missing from PATH: " + ", ".join(missing))
        if not args.apply:
            print("Preview only. Run again with --apply to register.")
            return
        if missing:
            parser.error("Install the missing CLI before applying.")
        for server in servers:
            register(server, paths[server.client])
    except (ValueError, OSError, subprocess.TimeoutExpired) as exc:
        parser.error(str(exc))
    except ExceptionGroup as exc:
        parser.error(
            f"MCP self-test failed. Run doctor in a clean environment. {exc.exceptions[0]}"
        )


if __name__ == "__main__":
    main()
