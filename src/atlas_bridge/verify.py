"""Isolated lifecycle verification for Atlas Bridge.

Default mode (`--mode local`) runs strictly in a temporary directory with synthetic data
and never contacts SSH, live queues, or user configuration files.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import tempfile
import tomllib
from pathlib import Path
from unittest.mock import patch

from atlas_bridge import endpoint, protocol

EXPECTED_TOOLS = {
    "atlas_context",
    "list_agents",
    "new_request_id",
    "send_request",
    "handover",
    "list_conversations",
    "read_conversation",
    "check_status",
    "wait_for_response",
    "cancel_task",
}


def check_tools(names: list[str]) -> None:
    if len(names) != len(EXPECTED_TOOLS) or set(names) != EXPECTED_TOOLS:
        raise ValueError("MCP tool names do not match the Atlas Bridge interface")


def verify_local() -> list[str]:
    """Run an isolated synthetic lifecycle across every configured agent."""
    from atlas_bridge import atlas_mcp as api

    verified: list[str] = []
    with tempfile.TemporaryDirectory() as root:

        def fake_call(agent: str, query: dict[str, object]) -> object:
            return endpoint.dispatch(root, agent, "atlas", query)

        with patch.object(api, "call", fake_call):
            for agent in protocol.AGENTS:

                def work(query: dict[str, object], _agent: str = agent) -> object:
                    return endpoint.dispatch(root, _agent, "worker", query)

                req_id = api.new_request_id()
                req = api.send_request(agent, "synthetic check", "sample body", req_id)
                cid = req["conversation_id"]
                retry = api.send_request(agent, "synthetic check", "sample body", req_id)
                protocol.check(retry["duplicate"] is True, "retry was not deduplicated")
                protocol.check(
                    api.check_status(agent, cid)["status"] == "pending", "unexpected initial status"
                )
                protocol.check(
                    api.wait_for_response(agent, cid, 0)["status"] == "pending",
                    "unexpected wait result",
                )
                protocol.check(work({"op": "peek"}) is True, "pending request missing")
                claim = work({"op": "claim"})
                protocol.check(isinstance(claim, dict), "claim failed")
                reply = protocol.make("fixture", "synthetic reply", "ok", claim["history"][-1])
                work({"op": "reply", "event": reply, "lease": claim["lease"]})
                protocol.check(
                    api.read_conversation(agent, cid)["status"] == "response", "reply missing"
                )
                followup_id = api.new_request_id()
                api.handover(agent, cid, "resume", "continue", followup_id)
                protocol.check(
                    api.cancel_task(agent, cid, followup_id)["status"] == "cancelled",
                    "cancel failed",
                )
                protocol.check(work({"op": "peek"}) is False, "cancelled work still pending")
                protocol.check(
                    api.list_conversations(agent)[0]["status"] == "cancelled", "incorrect listing"
                )
                verified.append(agent)
    return verified


async def verify_mcp_stdio(config_path: Path, config_format: str, server_name: str) -> None:
    """Explicitly connect to a user-supplied MCP stdio server config and verify tools."""
    from mcp import ClientSession
    from mcp.client.stdio import StdioServerParameters, stdio_client

    raw = config_path.read_text(encoding="utf-8-sig")
    if config_format == "toml":
        cfg = tomllib.loads(raw)["mcp_servers"][server_name]
    else:
        cfg = json.loads(raw)["mcpServers"][server_name]

    params = StdioServerParameters(
        command=cfg["command"],
        args=cfg.get("args", []),
        env=cfg.get("env"),
    )
    async with stdio_client(params) as (reader, writer):
        async with ClientSession(reader, writer) as session:
            await session.initialize()
            names = [tool.name for tool in (await session.list_tools()).tools]
            check_tools(names)
            print(f"Verified MCP stdio server '{server_name}' tools: {', '.join(names)}")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="atlas-bridge-verify",
        description="Run isolated Atlas Bridge verification checks.",
    )
    parser.add_argument(
        "--mode",
        choices=("local", "mcp-stdio"),
        default="local",
        help="Verification mode (default: local synthetic lifecycle).",
    )
    parser.add_argument(
        "--config",
        type=Path,
        help="Config path (required only for --mode mcp-stdio).",
    )
    parser.add_argument(
        "--format",
        choices=("toml", "json"),
        default="json",
        help="Config format for --mode mcp-stdio.",
    )
    parser.add_argument(
        "--server-name",
        default="atlas",
        help="Server key name for --mode mcp-stdio.",
    )
    return parser


def main(argv: list[str] | None = None) -> None:
    args = build_parser().parse_args(argv)
    if args.mode == "local":
        agents = verify_local()
        for agent in agents:
            print(f"{agent}: local lifecycle OK")
        return

    if args.config is None:
        raise SystemExit("--config is required for --mode mcp-stdio")
    asyncio.run(verify_mcp_stdio(args.config, args.format, args.server_name))


if __name__ == "__main__":
    main()
