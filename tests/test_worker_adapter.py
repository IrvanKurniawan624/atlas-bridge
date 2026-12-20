import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from atlas_bridge import endpoint, protocol, worker_adapter


class TestWorkerAdapter(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.queue = self.base / "queue"
        self.state = self.base / "state"

    def _exec(
        self,
        agent: str,
        op: str,
        *extra: str,
        stdin_data: dict[str, object] | str | None = None,
    ) -> object:
        def fake_invoke(
            host: str, query: dict[str, object], timeout: float | None = None
        ) -> object:
            return endpoint.dispatch(self.queue, agent, "worker", query)

        args = worker_adapter.build_parser().parse_args(
            [op, "--host", host_name(agent), "--agent", agent, *extra]
        )
        env = {
            **os.environ,
            "ATLAS_WORKER_STATE_DIR": str(self.state),
            "ATLAS_PEEK_INTERVAL": "30",
        }
        payload = ""
        if stdin_data is not None:
            payload = stdin_data if isinstance(stdin_data, str) else json.dumps(stdin_data)
        with (
            patch.dict(os.environ, env, clear=False),
            patch.object(worker_adapter, "invoke", fake_invoke),
            patch("sys.stdin", io.TextIOWrapper(io.BytesIO(payload.encode("utf-8")))),
        ):
            return worker_adapter.main(args)

    def test_full_adapter_lifecycle_and_gates(self) -> None:
        for agent in protocol.AGENTS:
            with self.subTest(agent=agent):
                self.assertEqual(self._exec(agent, "health")["endpoint"], agent)  # type: ignore[index]

                ev = protocol.make("cli", "Probe", "Synthetic only", agent=agent)
                endpoint.dispatch(self.queue, agent, "atlas", {"op": "send", "event": ev})

                # Peek and claim without --idle must fail and must NOT advance throttle tick.
                with self.assertRaises(ValueError):
                    self._exec(agent, "peek")
                self.assertFalse((self.state / agent / "tick").exists())
                with self.assertRaises(ValueError):
                    self._exec(agent, "claim")

                # First idle peek sees pending; second within interval is throttled.
                self.assertEqual(self._exec(agent, "peek", "--idle"), {"pending": True})
                self.assertIsNone(self._exec(agent, "peek", "--idle"))

                claimed = self._exec(agent, "claim", "--idle")
                self.assertFalse(claimed["human_approval"])  # type: ignore[index]
                self.assertEqual(claimed["history"], [ev])  # type: ignore[index]
                self.assertIsNone(self._exec(agent, "claim", "--idle"))

                ids = ("--conversation", ev["conversation_id"], "--task", ev["task_id"])
                self.assertEqual(self._exec(agent, "renew", *ids)["status"], "claimed")  # type: ignore[index]

                # Stale task rejected.
                with self.assertRaises(ValueError):
                    self._exec(
                        agent, "renew", "--conversation", ev["conversation_id"], "--task", "wrong"
                    )

                # Bad reply keys rejected.
                with self.assertRaises(ValueError):
                    self._exec(agent, "reply", *ids, stdin_data={"summary": "only"})

                reply = self._exec(
                    agent, "reply", *ids, stdin_data={"summary": "ack", "body": "fixture"}
                )
                self.assertEqual(reply["status"], "response")  # type: ignore[index]
                self.assertFalse((self.state / agent / f"{ev['conversation_id']}.json").exists())

                stored = endpoint.dispatch(
                    self.queue,
                    agent,
                    "atlas",
                    {"op": "read", "conversation_id": ev["conversation_id"]},
                )
                self.assertEqual(stored["history"][-1]["body"], "fixture")

    def test_failed_reply_and_retry_mismatch(self) -> None:
        agent = protocol.AGENTS[0]
        ev = protocol.make("cli", "Fail", "Synthetic", agent=agent)
        endpoint.dispatch(self.queue, agent, "atlas", {"op": "send", "event": ev})
        self._exec(agent, "claim", "--idle")
        ids = ("--conversation", ev["conversation_id"], "--task", ev["task_id"])

        # Persist reply locally, fail transport, then verify mismatched retry is rejected.
        def failing_invoke(
            host: str, query: dict[str, object], timeout: float | None = None
        ) -> object:
            if query["op"] == "reply":
                raise RuntimeError("transient drop")
            return endpoint.dispatch(self.queue, agent, "worker", query)

        args = worker_adapter.build_parser().parse_args(
            ["reply", "--host", "bridge", "--agent", agent, "--failed", *ids]
        )
        with (
            patch.dict(os.environ, {"ATLAS_WORKER_STATE_DIR": str(self.state)}),
            patch.object(worker_adapter, "invoke", failing_invoke),
            patch(
                "sys.stdin",
                io.TextIOWrapper(
                    io.BytesIO(json.dumps({"summary": "err", "body": "boom"}).encode())
                ),
            ),
        ):
            with self.assertRaises(RuntimeError):
                worker_adapter.main(args)

        with self.assertRaisesRegex(ValueError, "retry must match"):
            self._exec(
                agent, "reply", *ids, "--failed", stdin_data={"summary": "other", "body": "x"}
            )

        res = self._exec(
            agent, "reply", *ids, "--failed", stdin_data={"summary": "err", "body": "boom"}
        )
        self.assertEqual(res["status"], "failed")  # type: ignore[index]


def host_name(agent: str) -> str:
    return f"bridge-{agent}"


if __name__ == "__main__":
    unittest.main()
