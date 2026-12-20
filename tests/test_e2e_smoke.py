import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from atlas_bridge import atlas_mcp as api
from atlas_bridge import endpoint, protocol, worker_adapter
from atlas_bridge.agent_outbox import Queue


class TestEndToEndSmoke(unittest.TestCase):
    def test_isolated_synthetic_end_to_end_flow(self) -> None:
        """Exercise MCP -> queue -> worker adapter -> reply -> handover -> outbox."""
        agent = protocol.AGENTS[0]
        now = 1797746400

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            queue_dir = base / "queue"
            state_dir = base / "worker-state"
            outbox_dir = base / "outbox"

            def mcp_call(target: str, query: dict[str, object]) -> object:
                return endpoint.dispatch(queue_dir, target, "atlas", query)

            def adapter_call(
                op: str, *extra: str, stdin_body: dict[str, str] | None = None
            ) -> object:
                def fake_invoke(
                    host: str, query: dict[str, object], timeout: float | None = None
                ) -> object:
                    return endpoint.dispatch(queue_dir, agent, "worker", query)

                args = worker_adapter.build_parser().parse_args(
                    [op, "--host", "bridge.example.test", "--agent", agent, *extra]
                )
                payload = json.dumps(stdin_body).encode("utf-8") if stdin_body else b""
                with (
                    patch.dict(
                        os.environ,
                        {
                            "ATLAS_WORKER_STATE_DIR": str(state_dir),
                            "ATLAS_PEEK_INTERVAL": "0",
                            "ATLAS_RUNTIME": "example-engine",
                        },
                    ),
                    patch.object(worker_adapter, "invoke", fake_invoke),
                    patch("sys.stdin", io.TextIOWrapper(io.BytesIO(payload))),
                ):
                    return worker_adapter.main(args)

            with patch.object(api, "call", mcp_call):
                # 1. Controller queues synthetic request.
                req_id = api.new_request_id()
                queued = api.send_request(agent, "smoke-check", "hello synthetic worker", req_id)
                cid, tid = queued["conversation_id"], queued["task_id"]
                self.assertEqual(queued["status"], "pending")

                # 2. Worker peeks and claims only after confirming idle gate.
                self.assertEqual(adapter_call("peek", "--idle"), {"pending": True})
                claimed = adapter_call("claim", "--idle")
                self.assertEqual(claimed["human_approval"], False)  # type: ignore[index]
                self.assertEqual(api.check_status(agent, cid)["status"], "claimed")

                # 3. Worker renews lease and posts response.
                ids = ("--conversation", cid, "--task", tid)
                self.assertEqual(adapter_call("renew", *ids)["status"], "claimed")  # type: ignore[index]
                adapter_call(
                    "reply",
                    *ids,
                    stdin_body={"summary": "smoke-ok", "body": "synthetic reply received"},
                )

                # 4. Controller reads response and continues with a handover.
                thread = api.wait_for_response(agent, cid, 0)
                self.assertEqual(thread["status"], "response")
                self.assertEqual(thread["history"][-1]["body"], "synthetic reply received")

                self.assertEqual(thread["history"][-1]["runtime"], "example-engine")

                follow_id = api.new_request_id()
                api.handover(agent, cid, "follow-up", "continue synthetic flow", follow_id)
                self.assertEqual(api.cancel_task(agent, cid, follow_id)["status"], "cancelled")
                self.assertIsNone(adapter_call("peek", "--idle"))

                # 5. Worker records completion event in durable outbox and flushes once.
                outbox = Queue(outbox_dir, agent, lambda: now)
                outbox.add("atlas", tid, "smoke-check", "completed", now)
                delivered: list[dict[str, object]] = []
                self.assertEqual(outbox.flush(lambda row: delivered.append(row) is None), 1)
                self.assertEqual(len(delivered), 1)
                self.assertEqual(outbox.pending(), 0)


if __name__ == "__main__":
    unittest.main()
