"""Exercise only temporary queues with independent Rust and Python processes."""

import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from datetime import timedelta
from pathlib import Path

for name in list(os.environ):
    if name.startswith("ATLAS_"):
        del os.environ[name]
os.environ.update(ATLAS_AGENT_ID="control", ATLAS_AGENTS="alpha,beta")
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))
from atlas_bridge import endpoint, protocol  # noqa: E402

binary = sys.argv.pop(1)


class MixedQueue(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def rust(self, role, query, agent="alpha"):
        payload = json.dumps(query) if isinstance(query, dict) else query
        p = subprocess.run(
            [binary, "endpoint", agent, role, "--queue-dir", self.root],
            input=payload.encode(),
            capture_output=True,
            timeout=10,
        )
        result = json.loads(p.stdout)
        if p.returncode:
            self.assertEqual(p.returncode, 1)
            self.assertEqual(result, {"ok": False, "error": "Request rejected"})
            raise ValueError("rejected")
        self.assertTrue(result["ok"])
        return result["result"]

    def py(self, role, query, agent="alpha"):
        return endpoint.dispatch(self.root, agent, role, query)

    def path(self, event):
        return self.root / "alpha" / (event["conversation_id"] + ".json")

    def event(self, age=0):
        return protocol.make(
            "cli", "sample", "synthetic", now=protocol.utc() - timedelta(seconds=age)
        )

    def test_exchange_and_restart(self):
        for controller, worker in [(self.rust, self.py), (self.py, self.rust)]:
            first = self.event()
            cid = first["conversation_id"]
            request = dict(op="send", event=first)
            read = dict(op="read", conversation_id=cid)
            self.assertFalse(controller("atlas", request)["duplicate"])
            self.assertTrue(worker("worker", dict(op="peek")))
            claim = worker("worker", dict(op="claim"))
            self.assertEqual(claim["history"], [first])
            self.assertEqual(len(claim["lease"]), 48)
            self.assertEqual(controller("atlas", request), dict(status="claimed", duplicate=True))
            renew = dict(op="renew", conversation_id=cid, lease=claim["lease"])
            self.assertEqual(worker("worker", renew), dict(status="claimed"))
            self.assertRaises(ValueError, worker, "worker", renew | dict(lease="wrong"))
            answer = protocol.make("cli", "reply", "done", previous=first)
            reply = dict(op="reply", lease=claim["lease"], event=answer)
            self.assertRaises(ValueError, worker, "worker", reply | dict(lease="wrong"))
            self.assertFalse(worker("worker", reply)["duplicate"])
            self.assertTrue(worker("worker", reply)["duplicate"])
            self.assertEqual(
                controller("atlas", read), dict(status="response", history=[first, answer])
            )
            follow = protocol.make("cli", "next", "again", previous=answer)
            controller("atlas", dict(op="send", event=follow))
            second = worker("worker", dict(op="claim"))
            failed = protocol.make("cli", "failure", "stopped", previous=follow, kind="failed")
            worker("worker", dict(op="reply", lease=second["lease"], event=failed))
            self.assertEqual(controller("atlas", read)["status"], "failed")
            self.assertIsNone(worker("worker", dict(op="claim")))

    def test_competing_claims_and_recovery(self):
        for other in [self.rust, self.py]:
            event = self.event()
            self.rust("atlas", dict(op="send", event=event))
            path = self.path(event)
            # Simulate a crash between writing a temporary file and replacement.
            (path.parent / ".tmp-orphan").write_bytes(b"{")
            with ThreadPoolExecutor(max_workers=4) as pool:
                with endpoint.locked(path.parent / ".lock"):
                    jobs = [
                        pool.submit(run, "worker", dict(op="claim"))
                        for run in [self.rust, other, self.rust, other]
                    ]
                    time.sleep(0.2)
                    self.assertFalse(any(job.done() for job in jobs))
                claimed = [job.result() for job in jobs if job.result() is not None]
            self.assertEqual(len(claimed), 1)
            old = claimed[0]["lease"]
            cid = event["conversation_id"]
            cancel = dict(op="cancel", conversation_id=cid, task_id=event["task_id"])
            self.assertRaises(ValueError, self.rust, "atlas", cancel)
            data = json.loads(path.read_bytes())
            data["until"] = time.time() - 1
            endpoint.save(path, data)
            fresh = self.rust("worker", dict(op="claim"))
            self.assertNotEqual(old, fresh["lease"])
            self.assertRaises(
                ValueError, self.rust, "worker", dict(op="renew", lease=old, conversation_id=cid)
            )
            answer = protocol.make("cli", "reply", "done", previous=event)
            reply = dict(op="reply", event=answer, lease=old)
            self.assertRaises(ValueError, self.rust, "worker", reply)
            self.py("worker", reply | dict(lease=fresh["lease"]))

    def test_permissions_limits_and_corruption(self):
        for role, op in [
            ("worker", "list"),
            ("atlas", "claim"),
            ("worker", "read"),
            ("worker", "send"),
            ("atlas", "renew"),
            ("atlas", "peek"),
        ]:
            self.assertRaises(ValueError, self.rust, role, dict(op=op))
        for agent in ("../alpha", "other"):
            self.assertRaises(ValueError, self.rust, "atlas", dict(op="health"), agent)
        event = self.event()
        for raw in (
            dict(op="send", event=list(event.values())),
            dict(op="send", event=None),
            "{",
            " " * 65536 + '{"op":"health"}',
            dict(op="read", conversation_id="../outside"),
        ):
            self.assertRaises(ValueError, self.rust, "atlas", raw)
        for role in ["atlas", "worker"]:
            self.assertEqual(self.rust(role, dict(op="health")), self.py(role, dict(op="health")))
        self.assertRaises(ValueError, self.rust, "atlas", dict(op="send", event=self.event(100)))
        for _ in range(10):
            event = self.event()
            self.rust("atlas", dict(op="send", event=event))
        self.assertRaises(ValueError, self.rust, "atlas", dict(op="send", event=self.event()))
        self.assertTrue(self.rust("atlas", dict(op="send", event=event))["duplicate"])
        self.assertRaises(ValueError, self.rust, "atlas", dict(op="send", event=event), "beta")
        self.assertFalse(self.rust("worker", dict(op="peek"), "beta"))
        path = self.path(event)
        path.write_bytes(b"{")
        self.assertRaises(ValueError, self.rust, "atlas", dict(op="list"))
        self.assertEqual(path.read_bytes(), b"{")

    def test_damaged_record_and_list_window(self):
        self.py("worker", dict(op="health"))
        for i in range(52):
            event = self.event(300 - i)
            endpoint.save(self.path(event), dict(history=[event], cancelled=True))
        rows = self.rust("atlas", dict(op="list"))
        self.assertEqual(len(rows), 50)
        self.assertEqual(rows, self.py("atlas", dict(op="list")))
        path = self.path(event)
        endpoint.save(path, dict(history=[event | dict(source="beta")]))
        self.assertRaises(ValueError, self.rust, "worker", dict(op="claim"))

    def test_active_limit_expiry_and_retention(self):
        for i in range(20):
            event = self.event(62 + i)
            self.rust("atlas", dict(op="send", event=event))
        self.assertRaises(ValueError, self.rust, "atlas", dict(op="send", event=self.event()))
        self.assertEqual(self.rust("atlas", dict(op="list")), self.py("atlas", dict(op="list")))
        cancel = dict(
            op="cancel", conversation_id=event["conversation_id"], task_id=event["task_id"]
        )
        self.assertRaises(ValueError, self.rust, "atlas", cancel | dict(task_id="stale"))
        self.assertEqual(self.rust("atlas", cancel), self.py("atlas", cancel))
        self.assertRaises(ValueError, self.rust, "atlas", dict(op="send", event=event))
        path = self.path(event)
        old = time.time() - endpoint.RETENTION_SECONDS - 60
        os.utime(path, (old, old))
        self.assertEqual(len(self.rust("atlas", dict(op="list"))), 19)
        self.assertFalse(path.exists())
        expired = self.event(8000)
        endpoint.save(self.path(expired), dict(history=[expired]))
        read = dict(op="read", conversation_id=expired["conversation_id"])
        self.assertEqual(self.rust("atlas", read)["status"], "expired")


if __name__ == "__main__":
    unittest.main(verbosity=2)
