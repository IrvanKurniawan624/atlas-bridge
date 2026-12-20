import concurrent.futures
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from datetime import timedelta
from pathlib import Path
from unittest.mock import patch

from atlas_bridge import endpoint, protocol


class TestEndpoint(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def _run_subprocess(
        self, agent: str, role: str, payload: str
    ) -> subprocess.CompletedProcess[str]:
        env = {**os.environ, "ATLAS_QUEUE_DIR": str(self.root)}
        return subprocess.run(
            [sys.executable, "-m", "atlas_bridge.endpoint", agent, role],
            input=payload,
            capture_output=True,
            text=True,
            timeout=10,
            env=env,
        )

    def test_cross_agent_isolation_and_concurrent_claim(self) -> None:
        for i, agent in enumerate(protocol.AGENTS):
            other = protocol.AGENTS[(i + 1) % len(protocol.AGENTS)]
            event = protocol.make("cli", "Check", "Synthetic", agent=agent)
            send = json.dumps({"op": "send", "event": event})
            read = json.dumps({"op": "read", "conversation_id": event["conversation_id"]})

            self.assertEqual(self._run_subprocess(other, "atlas", send).returncode, 1)
            ok = json.loads(self._run_subprocess(agent, "atlas", send).stdout)
            self.assertTrue(ok["ok"])
            self.assertFalse(ok["result"]["duplicate"])

            dup = json.loads(self._run_subprocess(agent, "atlas", send).stdout)
            self.assertTrue(dup["result"]["duplicate"])

            self.assertEqual(self._run_subprocess(other, "atlas", read).returncode, 1)
            other_claim = json.loads(
                self._run_subprocess(other, "worker", json.dumps({"op": "claim"})).stdout
            )
            self.assertIsNone(other_claim["result"])

            self.assertEqual(
                self._run_subprocess(agent, "atlas", json.dumps({"op": "claim"})).returncode, 1
            )

            with concurrent.futures.ThreadPoolExecutor(2) as pool:
                results = list(
                    pool.map(
                        lambda _, _a=agent: json.loads(
                            self._run_subprocess(_a, "worker", json.dumps({"op": "claim"})).stdout
                        )["result"],
                        range(2),
                    )
                )
            winners = [r for r in results if r is not None]
            self.assertEqual(len(winners), 1)

            claim = winners[0]
            reply = protocol.make("worker", "Ack", "Synthetic response", claim["history"][-1])
            answer = {"op": "reply", "event": reply, "lease": claim["lease"]}

            self.assertEqual(
                self._run_subprocess(other, "worker", json.dumps(answer)).returncode, 1
            )
            self.assertEqual(
                self._run_subprocess(
                    agent, "worker", json.dumps({**answer, "lease": "wrong"})
                ).returncode,
                1,
            )

            renew = json.loads(
                self._run_subprocess(
                    agent,
                    "worker",
                    json.dumps(
                        {
                            "op": "renew",
                            "conversation_id": event["conversation_id"],
                            "lease": claim["lease"],
                        }
                    ),
                ).stdout
            )
            self.assertEqual(renew["result"]["status"], "claimed")

            first = json.loads(self._run_subprocess(agent, "worker", json.dumps(answer)).stdout)
            self.assertFalse(first["result"]["duplicate"])
            second = json.loads(self._run_subprocess(agent, "worker", json.dumps(answer)).stdout)
            self.assertTrue(second["result"]["duplicate"])

    def test_cancel_rules(self) -> None:
        agent = protocol.AGENTS[0]
        event = protocol.make("cli", "Cancel", "body", agent=agent)
        cid, tid = event["conversation_id"], event["task_id"]
        endpoint.dispatch(self.root, agent, "atlas", {"op": "send", "event": event})

        with self.assertRaises(ValueError):
            endpoint.dispatch(
                self.root, agent, "atlas", {"op": "cancel", "conversation_id": cid, "task_id": "x"}
            )
        self.assertEqual(
            endpoint.dispatch(
                self.root, agent, "atlas", {"op": "cancel", "conversation_id": cid, "task_id": tid}
            )["status"],
            "cancelled",
        )
        # Idempotent cancel on already cancelled pending record.
        self.assertEqual(
            endpoint.dispatch(
                self.root, agent, "atlas", {"op": "cancel", "conversation_id": cid, "task_id": tid}
            )["status"],
            "cancelled",
        )
        self.assertIsNone(endpoint.dispatch(self.root, agent, "worker", {"op": "claim"}))

        # Claimed task cannot be cancelled.
        ev2 = protocol.make("cli", "Active", "body", agent=agent)
        endpoint.dispatch(self.root, agent, "atlas", {"op": "send", "event": ev2})
        endpoint.dispatch(self.root, agent, "worker", {"op": "claim"})
        with self.assertRaises(ValueError):
            endpoint.dispatch(
                self.root,
                agent,
                "atlas",
                {
                    "op": "cancel",
                    "conversation_id": ev2["conversation_id"],
                    "task_id": ev2["task_id"],
                },
            )

    def test_malformed_and_oversized_inputs(self) -> None:
        agent = protocol.AGENTS[0]
        self.assertEqual(self._run_subprocess(agent, "atlas", "not-json").returncode, 1)
        self.assertEqual(self._run_subprocess(agent, "atlas", "[]").returncode, 1)
        self.assertEqual(
            self._run_subprocess(agent, "atlas", "x" * (endpoint.MAX_REQUEST_BYTES + 1)).returncode,
            1,
        )
        with self.assertRaises(ValueError):
            endpoint.dispatch(self.root, agent, "atlas", {"op": "send", "event": "bad"})  # type: ignore[arg-type]

    def test_corrupt_queue_entry_fails_explicitly(self) -> None:
        agent = protocol.AGENTS[0]
        folder = self.root / agent
        folder.mkdir(parents=True)
        (folder / "bad.json").write_text("{corrupt", encoding="utf-8")
        with self.assertRaises(ValueError):
            endpoint.dispatch(self.root, agent, "atlas", {"op": "list"})

    def test_rate_limit_and_stale_request(self) -> None:
        agent = protocol.AGENTS[0]
        for i in range(endpoint.MAX_REQUESTS_PER_MINUTE):
            ev = protocol.make("cli", f"req-{i}", "body", agent=agent)
            endpoint.dispatch(self.root, agent, "atlas", {"op": "send", "event": ev})
        extra = protocol.make("cli", "overflow", "body", agent=agent)
        with self.assertRaisesRegex(ValueError, "rate limited"):
            endpoint.dispatch(self.root, agent, "atlas", {"op": "send", "event": extra})

        other = protocol.AGENTS[1]
        old_time = protocol.utc() - timedelta(seconds=120)
        stale = protocol.make("cli", "old", "body", now=old_time, agent=other)
        with self.assertRaisesRegex(ValueError, "stale request"):
            endpoint.dispatch(self.root, other, "atlas", {"op": "send", "event": stale})

    def test_old_terminal_entries_pruned(self) -> None:
        agent = protocol.AGENTS[0]
        ev = protocol.make("cli", "prune-me", "body", agent=agent)
        endpoint.dispatch(self.root, agent, "atlas", {"op": "send", "event": ev})
        endpoint.dispatch(
            self.root,
            agent,
            "atlas",
            {"op": "cancel", "conversation_id": ev["conversation_id"], "task_id": ev["task_id"]},
        )
        entry = self.root / agent / f"{ev['conversation_id']}.json"
        old = time.time() - endpoint.RETENTION_SECONDS - 10
        os.utime(entry, (old, old))
        self.assertEqual(endpoint.dispatch(self.root, agent, "atlas", {"op": "list"}), [])
        self.assertFalse(entry.exists())

    def test_health_and_empty_peek(self) -> None:
        agent = protocol.AGENTS[0]
        with patch.object(protocol, "AGENTS", (agent,)):
            h = endpoint.dispatch(self.root, agent, "worker", {"op": "health"})
            self.assertEqual(h, {"endpoint": agent, "role": "worker", "version": 1})
            self.assertFalse(endpoint.dispatch(self.root, agent, "worker", {"op": "peek"}))


if __name__ == "__main__":
    unittest.main()
