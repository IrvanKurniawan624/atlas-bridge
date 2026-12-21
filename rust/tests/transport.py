"""Offline CLI, forced-command and Linux socket integration tests."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import contextmanager
from pathlib import Path
from uuid import uuid4

for name in list(os.environ):
    if name.startswith(("ATLAS_", "SSH_", "LISTEN_")):
        del os.environ[name]
os.environ.update(ATLAS_AGENT_ID="control", ATLAS_AGENTS="alpha,beta")
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))
from atlas_bridge import endpoint, protocol, worker_client  # noqa: E402

binary = Path(sys.argv.pop(1)).resolve()
linux = sys.platform == "linux"


class Transport(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.env = dict(os.environ, ATLAS_QUEUE_DIR=tmp.name)
        self.event = self.root / "prepared.json"

    def call(self, tool, *args, payload=None, reject=False, **settings):
        data = payload if isinstance(payload, bytes) else json.dumps(payload).encode() + b"\n"
        proc = subprocess.run(
            [binary, tool, *args],
            input=data,
            capture_output=True,
            timeout=10,
            env=self.env | settings,
            cwd=self.root,
        )
        if reject:
            self.assertNotEqual(proc.returncode, 0)
            return proc
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return json.loads(proc.stdout)

    def prepare(self, *args, **kwargs):
        return self.call(
            "client",
            "alpha",
            "prepare",
            "--runtime",
            "cli",
            "--summary",
            "test",
            "--body",
            "hello ☀",
            "--event",
            self.event,
            *args,
            **kwargs,
        )

    def test_prepare_and_gateway(self):
        receipt = self.prepare()
        event = json.loads(self.event.read_bytes())
        self.assertEqual(event["task_id"], receipt["task_id"])
        protocol.validate(event, "control")
        self.prepare(reject=True)
        self.assertEqual(event, json.loads(self.event.read_bytes()))
        if linux:
            self.assertEqual(self.event.stat().st_mode & 0o777, 0o600)
        request = dict(agent="alpha", request=dict(op="send", event=event))
        for invalid in [
            request | dict(role="worker"),
            request | dict(agent="beta"),
            request | dict(agent="../alpha"),
            request | dict(request=dict(op="claim")),
            b"x" * 65537,
            b"[]",
            b'{"agent":"alpha","agent":"beta","request":{"op":"health"}}',
        ]:
            p = self.call("gateway", payload=invalid, reject=True)
            self.assertEqual(
                json.loads(p.stdout), dict(ok=False, error="Rejected by Atlas endpoint")
            )
        self.call("gateway", payload=request, SSH_ORIGINAL_COMMAND="unexpected", reject=True)
        self.call("gateway", payload=request, ATLAS_QUEUE_DIR="", reject=True)
        self.assertFalse(self.call("gateway", payload=request)["result"]["duplicate"])
        self.assertTrue(self.call("gateway", payload=request)["result"]["duplicate"])
        self.assertEqual(
            endpoint.dispatch(self.root, "alpha", "worker", dict(op="claim"))["history"], [event]
        )

    @unittest.skipUnless(linux, "isolated POSIX OpenSSH stand-in")
    def test_ssh_routes(self):
        # This process can resolve only the temporary stand-in, never real ssh.
        mock = self.root / "ssh"
        mock.write_text(
            """#!/usr/bin/python3
import os,sys
a=sys.argv[1:]
env=os.environ
if env.get("NONZERO"):
    print('{"ok":true,"result":{}}')
    sys.exit(255)
if env.get("OVERSIZE"):
    print(" "*524289+'{"ok":true,"result":{}}')
    sys.exit(0)
if env.get("BROKEN"):
    print(env["BROKEN"])
    sys.exit(0)
if a[0]=="-F":
    assert a==["-F","none","-T","-a","-x","-i",env["ATLAS_SSH_KEY"],
               "-o","BatchMode=yes","-o","IdentitiesOnly=yes","-o","StrictHostKeyChecking=yes",
               "-o","UpdateHostKeys=no","-o","ClearAllForwardings=yes",
               "-o","ConnectTimeout=6","fixture@invalid"]
    os.execl(env["GATEWAY"],"atlas-bridge","gateway")
assert a==["-T","-a","-x","-o","BatchMode=yes","-o","StrictHostKeyChecking=yes",
               "-o","ClearAllForwardings=yes","test-alpha"]
os.execl(env["ENDPOINT"],"atlas-bridge","endpoint","alpha","atlas","--queue-dir",env["ATLAS_QUEUE_DIR"])
""",
            encoding="utf8",
        )
        mock.chmod(0o700)
        key = self.root / "synthetic key"
        key.touch()
        self.env.update(
            PATH=str(self.root),
            GATEWAY=str(binary),
            ENDPOINT=str(binary),
            ATLAS_SSH_KEY=str(key),
            ATLAS_SSH_TARGET="fixture@invalid",
            ATLAS_SSH_ALIAS_PREFIX="test-",
        )
        cid = self.prepare()["conversation_id"]
        send = ("client", "alpha", "send", "--event", self.event)
        self.assertFalse(self.call(*send)["duplicate"])
        self.assertTrue(self.call(*send, "--gateway")["duplicate"])
        self.assertEqual(
            self.call("client", "alpha", "list", "--ssh-prefix", "test-")[0]["conversation_id"], cid
        )
        self.assertEqual(
            self.call("client", "alpha", "wait", "--seconds", "0", "--conversation", cid)["status"],
            "pending",
        )
        claim = endpoint.dispatch(self.root, "alpha", "worker", dict(op="claim"))
        reply = protocol.make("cli", "reply", "done", claim["history"][0])
        endpoint.dispatch(
            self.root, "alpha", "worker", dict(op="reply", lease=claim["lease"], event=reply)
        )
        self.assertEqual(
            self.call("client", "alpha", "read", "--conversation", cid, "--gateway")["status"],
            "response",
        )
        self.event = self.root / "next.json"
        self.prepare("--conversation", cid, "--handover")
        follow = json.loads(self.event.read_bytes())
        self.assertEqual((follow["type"], follow["parent_task_id"]), ("handover", reply["task_id"]))
        self.assertFalse(self.call(*send[:-1], self.event, "--gateway")["duplicate"])
        self.call("client", "alpha", "list", NONZERO="1", reject=True)
        self.call("client", "alpha", "list", OVERSIZE="1", reject=True)
        for bad in ("not json", '{"ok":true}', '{"ok":false,"result":null}'):
            self.call("client", "alpha", "list", BROKEN=bad, reject=True)
        self.call("client", "alpha", "list", "--ssh-prefix=-oBad", reject=True)
        self.call("client", "alpha", "list", "--gateway", ATLAS_SSH_TARGET="-oBad", reject=True)

    @contextmanager
    def server(self, python=False):
        import socket

        with socket.socket(socket.AF_UNIX) as sock:
            sock.bind("\0" + self.env["ATLAS_SOCKET_NAME"])
            sock.listen()
            fd = sock.fileno()
            bootstrap = """
import os,sys
os.dup2(int(sys.argv[1]),3,inheritable=True)
os.environ.update(LISTEN_PID=str(os.getpid()),LISTEN_FDS="1")
if sys.argv[2]=="python":
    sys.path.insert(0,sys.argv[3])
    from atlas_bridge import workers
    workers.main()
else:
    os.execl(sys.argv[2],"atlas-bridge","workers")
"""
            with subprocess.Popen(
                [
                    sys.executable,
                    "-I",
                    "-B",
                    "-c",
                    bootstrap,
                    str(fd),
                    "python" if python else binary,
                    sys.path[0],
                ],
                pass_fds=(fd,),
                env=self.env,
            ) as proc:
                try:
                    yield proc
                finally:
                    proc.terminate()
                    proc.wait(timeout=5)

    @unittest.skipUnless(linux, "Linux peer credentials")
    def test_worker_deadline_uses_no_extra_tasks(self):
        import pwd
        import socket
        import time

        user = pwd.getpwuid(os.getuid()).pw_name
        name = "atlas-test-" + uuid4().hex
        self.env.update(ATLAS_AGENTS=user, ATLAS_SOCKET_NAME=name, ATLAS_SERVER_USER=user)
        with self.server() as proc, socket.socket(socket.AF_UNIX) as conn:
            conn.settimeout(4)
            conn.connect("\0" + name)
            conn.sendall(b'{"op":')
            # Wait for accept while the worker is blocked on a partial frame.
            root = Path(f"/proc/{proc.pid}")
            end = time.monotonic() + 2
            while len(list((root / "fd").iterdir())) < 5:
                self.assertLess(time.monotonic(), end)
                time.sleep(0.01)
            time.sleep(0.05)
            self.assertEqual(len(list((root / "task").iterdir())), 1)
            conn.sendall(b'"health"}\n')
            self.assertTrue(json.loads(conn.makefile("rb").readline())["ok"])

    @unittest.skipUnless(linux, "Linux peer credentials")
    def test_authenticated_workers(self):
        import pwd
        from unittest.mock import patch

        user = pwd.getpwuid(os.getuid()).pw_name
        wrong = "nobody" if user == "root" else "root"
        self.env.update(
            ATLAS_AGENTS=user, ATLAS_SOCKET_NAME="atlas-test-" + uuid4().hex, ATLAS_SERVER_USER=user
        )
        self.call("workers", reject=True)
        launcher = self.root / "atlas-worker"
        launcher.symlink_to(binary)
        with patch.dict(os.environ, self.env), patch.object(protocol, "AGENTS", (user,)):
            for python in [False, True]:
                with self.server(python):
                    health = subprocess.check_output([launcher, "health"], env=self.env, timeout=10)
                    self.assertEqual(json.loads(health)["result"]["endpoint"], user)
                    self.assertEqual(
                        self.call("worker-client", "health")["result"]["endpoint"], user
                    )
                    self.call("worker-client", "peek", ATLAS_SERVER_USER=wrong, reject=True)
                    self.call("worker-client", payload=dict(op="list"), reject=True)
                    event = protocol.make("cli", "worker", "test", agent=user)
                    endpoint.dispatch(self.root, user, "atlas", dict(op="send", event=event))
                    self.assertTrue(worker_client.call(dict(op="peek"))["result"])
                    claim = self.call("worker-client", "claim")["result"]
                    self.assertEqual(claim["history"], [event])
                    reply = protocol.make("cli", "reply", "ok", event)
                    self.assertTrue(
                        self.call(
                            "worker-client",
                            payload=dict(op="reply", event=reply, lease=claim["lease"]),
                        )["ok"]
                    )
            self.env["ATLAS_AGENTS"] = wrong
            with self.server():
                self.assertFalse(worker_client.call(dict(op="health"))["ok"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
