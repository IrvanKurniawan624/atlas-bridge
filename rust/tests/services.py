"""Offline stdio and worker adapter tests. All paths and queues are disposable."""

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import contextmanager
from pathlib import Path
from uuid import UUID, uuid4, uuid5

for name in list(os.environ):
    if name.startswith(("ATLAS_", "SSH_")):
        del os.environ[name]
os.environ.update(ATLAS_AGENT_ID="control", ATLAS_AGENTS="alpha,beta")
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))
from atlas_bridge import endpoint, protocol, worker_adapter  # noqa: E402

bins = Path(sys.argv.pop(1)).resolve()
mcp_bin = bins / ("atlas-bridge-mcp.exe" if os.name == "nt" else "atlas-bridge-mcp")
adapter = bins / "atlas-bridge-adapter"
linux = sys.platform == "linux"


class Services(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.env = dict(
            os.environ,
            ATLAS_WORKER_STATE_DIR=str(self.root / "state"),
            ATLAS_QUEUE_DIR=str(self.root / "queue"),
            ATLAS_VAULT=tmp.name,
            ATLAS_SSH_TARGET="fixture@invalid",
            ATLAS_SSH_KEY=str(self.root / "empty"),
            PATH=tmp.name,
        )
        (self.root / "empty").touch()
        if linux:
            ssh = self.root / "ssh"
            ssh.write_text(
                """#!/usr/bin/python3
import json,os,subprocess,sys
from pathlib import Path
root=Path.cwd()
raw=sys.stdin.buffer.readline()
query=json.loads(raw)
if sys.argv[1]=="-F":
    assert sys.argv[-1]=="fixture@invalid"
    cmd=[os.environ["GATEWAY"]]
    op=query["request"]["op"]
else:
    assert sys.argv[-2:]==["test-worker","/usr/local/bin/atlas-worker"]
    assert all(s in sys.argv for s in ("StrictHostKeyChecking=yes","BatchMode=yes",
                                       "ClearAllForwardings=yes","ConnectTimeout=8"))
    cmd=[os.environ["ENDPOINT"],"alpha","worker","--queue-dir",os.environ["ATLAS_QUEUE_DIR"]]
    op=query["op"]
with (root/"calls").open("a") as f:
    print(op,file=f)
if os.environ.get("FAIL")==op:
    print(os.environ.get("WHY","Connection reset"),file=sys.stderr)
    sys.exit(255)
p=subprocess.run(cmd,input=raw,capture_output=True)
if os.environ.get("LOST")==op:
    print("Connection closed",file=sys.stderr)
    sys.exit(255)
sys.stdout.buffer.write(p.stdout)
sys.exit(p.returncode)
""",
                encoding="utf8",
            )
            ssh.chmod(0o700)
            self.env.update(
                ENDPOINT=str(bins / "atlas-bridge-endpoint"),
                GATEWAY=str(bins / "atlas-bridge-gateway"),
            )

    @contextmanager
    def server(self, demo=True, **env):
        with subprocess.Popen(
            [mcp_bin, *(["--demo"] if demo else [])],
            env=self.env | env,
            cwd=self.root,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        ) as proc:

            def rpc(method, params, notify=False):
                req = dict(jsonrpc="2.0", method=method, params=params)
                if not notify:
                    req["id"] = 1
                proc.stdin.write(json.dumps(req).encode() + b"\n")
                proc.stdin.flush()
                if not notify:
                    msg = json.loads(proc.stdout.readline())
                    self.assertNotIn("error", msg)
                    return msg["result"]

            def call(name, reject=False, **args):
                reply = rpc("tools/call", dict(name=name, arguments=args))
                self.assertEqual(reply.get("isError", False), reject, reply)
                if name == "list_conversations" and not reject:
                    self.assertEqual(
                        [json.loads(v["text"]) for v in reply["content"]],
                        reply["structuredContent"]["result"],
                    )
                return reply.get("structuredContent")

            try:
                init = rpc(
                    "initialize",
                    dict(
                        protocolVersion="2025-06-18",
                        capabilities={},
                        clientInfo=dict(name="fixture", version="1"),
                    ),
                )
                self.assertEqual(init["serverInfo"]["name"], "Atlas")
                rpc("notifications/initialized", {}, True)
                self.assertEqual(len(rpc("tools/list", {})["tools"]), 10)
                yield call
            finally:
                proc.stdin.close()
                proc.wait(timeout=8)

    def test_echo(self):
        with self.server() as call:
            self.assertIn("demo", call("atlas_context"))
            self.assertEqual(
                call("list_agents", probe=True)["alpha"]["worker_runtime"], "demo-echo"
            )
            uid = UUID(call("new_request_id")["result"])
            self.assertEqual(uid.version, 4)
            payload = dict(
                agent="alpha", request_id=str(uid), summary="example", body="synthetic ☀"
            )
            first = call("send_request", **payload)
            self.assertEqual(first["status"], "response")
            cid = str(uuid5(uid, "alpha"))
            self.assertEqual(first["conversation_id"], cid)
            self.assertTrue(call("send_request", **payload)["duplicate"])
            call("send_request", True, **(payload | dict(body="changed")))
            call("send_request", True, **(payload | dict(agent="unknown")))
            call("send_request", True, **(payload | dict(request_id=cid)))
            thread = dict(agent="alpha", conversation_id=cid)
            row = call("read_conversation", **thread)
            self.assertEqual(row["history"][0]["event_id"], str(uuid5(uid, cid)))
            self.assertEqual(row["history"][1]["body"], payload["body"])
            follow = payload | thread | dict(request_id=str(uuid4()))
            self.assertFalse(call("handover", **follow)["duplicate"])
            self.assertTrue(call("handover", **follow)["duplicate"])
            self.assertEqual(len(call("wait_for_response", seconds=0, **thread)["history"]), 4)
            status = call("check_status", **thread)
            self.assertEqual(set(status), {"turn", "status", "expires_at", "task_id"})
            self.assertEqual(status["turn"], 4)
            self.assertEqual(len(call("list_conversations", agent="alpha")["result"]), 1)
            call("cancel_task", True, task_id=follow["request_id"], **thread)
        self.assertFalse((self.root / "calls").exists())
        with self.server() as call:
            self.assertEqual(call("list_conversations", agent="alpha")["result"], [])

    def test_configuration(self):
        with self.server(ATLAS_AGENTS="beta,alpha") as call:
            self.assertEqual(list(call("list_agents")), ["beta", "alpha"])
        with self.server(ATLAS_AGENTS="beta") as call:
            call("list_conversations", True, agent="alpha")
            self.assertEqual(call("list_conversations", agent="beta")["result"], [])

    def test_notes(self):
        (self.root / "start.md").write_bytes(b"\xef\xbb\xbfhello")
        (self.root / "current.md").write_bytes(b"today")
        (self.root / "network.md").write_bytes(b"x" * 65537)
        with self.server(False, ATLAS_NOTE_BRIDGE="../outside.md") as call:
            self.assertEqual(call("atlas_context"), dict(start="hello", current="today"))
            for topic in ["network", "bridge", "unknown"]:
                call("atlas_context", True, topic=topic)
        self.assertFalse((self.root / "calls").exists())

    @unittest.skipUnless(linux, "Linux isolated SSH stand-in")
    def test_full_exchange(self):
        with self.server(False, ATLAS_RUNTIME="test-controller") as call:
            uid = call("new_request_id")["result"]
            receipt = call(
                "send_request", agent="alpha", summary="sample", body="hello", request_id=uid
            )
            cid = receipt["conversation_id"]
            self.assertEqual(receipt["status"], "pending")
            self.assertTrue(self.worker("peek", "--idle")["pending"])
            claim = self.worker("claim", "--idle")
            self.assertEqual(claim["history"][0]["runtime"], "test-controller")
            call("cancel_task", True, agent="alpha", conversation_id=cid, task_id=uid)
            flags = ["--conversation", cid, "--task", uid]
            self.assertEqual(self.worker("renew", *flags)["status"], "claimed")
            self.worker("reply", *flags, data=dict(summary="done", body="received"))
            row = call("wait_for_response", agent="alpha", conversation_id=cid, seconds=0)
            self.assertEqual(row["history"][-1]["body"], "received")
            self.assertEqual(row["status"], "response")

    @unittest.skipUnless(linux, "Linux isolated SSH stand-in")
    def test_lost_ack_and_cancel(self):
        with self.server(False, LOST="send") as call:
            uid = str(uuid4())
            submitted = call(
                "send_request", agent="alpha", request_id=uid, summary="test", body="sample"
            )
            self.assertTrue(submitted["duplicate"])
            self.assertEqual(self.calls(), ["send", "read"])
            self.assertEqual(
                call(
                    "cancel_task",
                    agent="alpha",
                    conversation_id=submitted["conversation_id"],
                    task_id=uid,
                )["status"],
                "cancelled",
            )

    def calls(self):
        return (self.root / "calls").read_text().splitlines()

    def worker(self, op, *args, code=0, data=None, **env):
        p = subprocess.run(
            [adapter, op, "--host", "test-worker", "--agent", "alpha", *args],
            input=json.dumps(data).encode() + b"\n",
            env=self.env | env,
            capture_output=True,
            cwd=self.root,
            timeout=12,
        )
        self.assertEqual(p.returncode, code, p.stderr)
        if code:
            self.assertFalse(p.stdout)
        return json.loads(p.stdout) if p.stdout else None

    @unittest.skipUnless(linux, "Linux isolated SSH stand-in")
    def test_adapter(self):
        event = protocol.make("cli", "sample", "hello")
        endpoint.dispatch(self.root / "queue", "alpha", "atlas", dict(op="send", event=event))
        for op in ("peek", "claim"):
            self.worker(op, code=1)
        self.assertFalse((self.root / "calls").exists())
        state = self.root / "state" / "alpha"
        with worker_adapter._try_exclusive_lock(state / ".lock"):
            self.worker("health", code=2)
        self.assertTrue(self.worker("peek", "--idle")["pending"])
        self.assertIsNone(self.worker("peek", "--idle"))
        self.worker("health", code=1, FAIL="health")
        self.assertEqual(self.calls(), ["peek", "health", "health"])
        self.worker("health", code=1, FAIL="health", WHY="Permission denied connection reset")
        self.assertEqual(len(self.calls()), 4)
        self.worker("claim", "--idle", code=1, FAIL="claim")
        self.assertEqual(self.calls().count("claim"), 1)
        claim = self.worker("claim", "--idle")
        self.assertFalse(claim["human_approval"])
        self.assertNotIn("lease", claim)
        cid = event["conversation_id"]
        path = state / (cid + ".json")
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        flags = ["--conversation", cid, "--task", event["task_id"]]
        self.worker("renew", *flags[:-1], str(uuid4()), code=1)
        self.assertEqual(self.worker("renew", *flags)["status"], "claimed")
        reply = dict(summary="bad", body="failed")
        self.worker("reply", *flags, data=reply | dict(extra=True), code=1)
        self.worker("reply", *flags, "--failed", data=reply, code=1, LOST="reply")
        self.assertEqual(self.calls().count("reply"), 1)
        self.assertEqual(json.loads(path.read_bytes())["reply"]["type"], "failed")
        self.worker("reply", *flags, "--failed", data=reply | dict(body="changed"), code=1)
        self.worker("reply", *flags, data=reply, code=1)
        self.assertTrue(self.worker("reply", *flags, "--failed", data=reply)["duplicate"])
        self.assertFalse(path.exists())
        state.chmod(0o755)
        self.worker("health", code=1)

    @unittest.skipUnless(
        importlib.util.find_spec("mcp"), "install the Python mcp extra for SDK checks"
    )
    def test_python_sdk(self):
        import asyncio

        from mcp import ClientSession, StdioServerParameters
        from mcp.client.stdio import stdio_client

        from atlas_bridge.atlas_mcp import MC

        async def verify():
            server = StdioServerParameters(
                command=str(mcp_bin), args=["--demo"], env=self.env, cwd=self.root
            )
            async with stdio_client(server) as streams, ClientSession(*streams) as client:
                await client.initialize()
                tools = (await client.list_tools()).tools

                def export(items):
                    return [
                        t.model_dump(mode="json", by_alias=True, exclude_none=True) for t in items
                    ]

                self.assertEqual(export(tools), export(await MC.list_tools()))
                response = await client.call_tool("new_request_id", {})
                self.assertEqual(response.content[0].text, response.structuredContent["result"])
                status = await client.call_tool("list_agents", {"probe": True})
                self.assertFalse(status.isError)
                sent = await client.call_tool(
                    "send_request",
                    dict(
                        agent="alpha",
                        summary="demo",
                        body="ping",
                        request_id=response.content[0].text,
                    ),
                )
                cid = json.loads(sent.content[0].text)["conversation_id"]
                row = await client.call_tool(
                    "read_conversation", dict(agent="alpha", conversation_id=cid)
                )
                self.assertEqual(json.loads(row.content[0].text)["history"][-1]["body"], "ping")

        asyncio.run(verify())


if __name__ == "__main__":
    unittest.main(verbosity=2)
