"""Run a single synthetic scenario. Only an explicit --model contacts a local service."""

import argparse
import asyncio
import json
import os
import sys
import tempfile
from http.client import HTTPConnection
from pathlib import Path


def count_words(body):
    return f"{len(body.split())} words"


def local_reply(body, model):
    if not model:
        return "Simulated model reply"
    conn = HTTPConnection("127.0.0.1", 11434, timeout=30)
    try:
        payload = json.dumps(
            {"model": model, "messages": [{"role": "user", "content": body}], "stream": False}
        )
        conn.request("POST", "/v1/chat/completions", payload, {"Content-Type": "application/json"})
        response = conn.getresponse()
        if response.status != 200:
            raise ValueError(f"Local server returned HTTP {response.status}")
        content = json.loads(response.read(65536))["choices"][0]["message"]["content"]
        if not isinstance(content, str) or not 0 < len(content.strip().encode()) <= 8192:
            raise ValueError("Expected a short text response")
        return content.strip()
    finally:
        conn.close()


async def discover():
    from mcp import ClientSession
    from mcp.client.stdio import StdioServerParameters, stdio_client

    from atlas_bridge.verify import check_tools

    server = StdioServerParameters(
        command=sys.executable,
        args=["-I", "-m", "atlas_bridge.atlas_mcp"],
        env={"ATLAS_AGENTS": "alpha,beta"},
    )
    async with stdio_client(server) as streams, ClientSession(*streams) as session:
        await session.initialize()
        tools = await session.list_tools()
        check_tools([tool.name for tool in tools.tools])
        result = await session.call_tool("list_agents", {"probe": False})
        if result.isError:
            raise RuntimeError("Route discovery failed")
        print(f"{len(tools.tools)} tools")
        print(result.content[0].text)


def exchange(root, agent, handler, *, human_waiting=False):
    from atlas_bridge import endpoint, protocol

    def call(role, op, **kwargs):
        return endpoint.dispatch(root, agent, role, {"op": op, **kwargs})

    event = protocol.make("demo", "Greeting", "Hello from Atlas Bridge", agent=agent)
    cid = event["conversation_id"]
    print(agent, call("atlas", "send", event=event)["status"], sep=" | ")
    if human_waiting:
        print(agent, "deferred for human message", sep=" | ")
        return
    claim = call("worker", "claim")
    if not claim:
        raise RuntimeError("Expected one pending request")
    print(agent, "claimed", sep=" | ")
    task = claim["history"][-1]
    reply = protocol.make("example", "Result", handler(task["body"]), task)
    call("worker", "reply", lease=claim["lease"], event=reply)
    thread = call("atlas", "read", conversation_id=cid)
    print(agent, thread["status"], thread["history"][-1]["body"], sep=" | ")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "scenario", choices=["echo", "custom", "multi", "telegram", "local-llm", "mcp"]
    )
    parser.add_argument("--model", help="Opt into a local chat server at 127.0.0.1:11434")
    args = parser.parse_args()
    if args.model and args.scenario != "local-llm":
        parser.error("--model requires local-llm")
    for key in tuple(os.environ):
        if key.startswith("ATLAS_"):
            del os.environ[key]
    if args.scenario == "mcp":
        asyncio.run(discover())
        return
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        if args.scenario == "local-llm":
            exchange(root, "alpha", lambda body: local_reply(body, args.model))
        elif args.scenario == "custom":
            exchange(root, "alpha", count_words)
        else:
            exchange(root, "alpha", str, human_waiting=args.scenario == "telegram")
            if args.scenario == "multi":
                exchange(root, "beta", count_words)


if __name__ == "__main__":
    main()
