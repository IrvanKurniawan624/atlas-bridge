import os
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from atlas_bridge import atlas_mcp as api
from atlas_bridge import endpoint, protocol


class TestRecovery(unittest.TestCase):
    def test_worker_lease_renewal_and_expiry_reclaim(self) -> None:
        for agent in protocol.AGENTS:
            with self.subTest(agent=agent), tempfile.TemporaryDirectory() as root:

                def fake_dispatch(target: str, query: dict[str, object]) -> object:
                    return endpoint.dispatch(root, target, "atlas", query)

                def worker(op: str, _agent: str = agent, **kw: object) -> object:
                    return endpoint.dispatch(root, _agent, "worker", {"op": op, **kw})

                with patch.object(api, "call", fake_dispatch):
                    req_id = api.new_request_id()
                    cid = api.send_request(agent, "test", "recovery", req_id)["conversation_id"]
                    old_claim = worker("claim")
                    assert isinstance(old_claim, dict)
                    self.assertIsNone(worker("claim"))

                    now = time.time()
                    with patch("atlas_bridge.endpoint.time.time", return_value=now + 90):
                        worker("renew", conversation_id=cid, lease=old_claim["lease"])
                    with patch("atlas_bridge.endpoint.time.time", return_value=now + 150):
                        self.assertIsNone(worker("claim"))
                    with patch("atlas_bridge.endpoint.time.time", return_value=now + 220):
                        new_claim = worker("claim")
                        assert isinstance(new_claim, dict)
                        self.assertNotEqual(old_claim["lease"], new_claim["lease"])
                        reply = protocol.make("fixture", "test", "ok", new_claim["history"][-1])
                        with self.assertRaises(ValueError):
                            worker("reply", lease=old_claim["lease"], event=reply)
                        self.assertFalse(
                            worker("reply", lease=new_claim["lease"], event=reply)["duplicate"]  # type: ignore[index]
                        )
                        self.assertTrue(
                            worker("reply", lease=new_claim["lease"], event=reply)["duplicate"]  # type: ignore[index]
                        )
                        self.assertEqual(len(api.read_conversation(agent, cid)["history"]), 2)

    def test_lost_ack_reconciles_without_duplicate(self) -> None:
        with tempfile.TemporaryDirectory() as root:

            def lost_ack(agent: str, query: dict[str, object]) -> object:
                res = endpoint.dispatch(root, agent, "atlas", query)
                if query["op"] == "send":
                    raise ValueError("timeout after enqueue")
                return res

            with patch.object(api, "call", lost_ack):
                for agent in protocol.AGENTS:
                    req_id = api.new_request_id()
                    for _ in range(2):
                        req = api.send_request(agent, "test", "retry", req_id)
                        self.assertEqual(req["status"], "pending")
                    self.assertEqual(
                        len(api.read_conversation(agent, req["conversation_id"])["history"]), 1
                    )

    def test_wait_recovers_from_short_outage(self) -> None:
        with patch.object(
            api,
            "read",
            side_effect=[api.BridgeUnavailable("timeout"), {"status": "response"}],
        ) as read_mock:
            res = api.wait_for_response(protocol.AGENTS[0], api.new_request_id(), 10)
            self.assertEqual(res["status"], "response")
            self.assertEqual(read_mock.call_count, 2)

    def test_wait_stops_after_second_failure(self) -> None:
        with patch.object(
            api,
            "read",
            side_effect=api.BridgeUnavailable("timeout"),
        ) as read_mock:
            with self.assertRaises(api.BridgeUnavailable):
                api.wait_for_response(protocol.AGENTS[1], api.new_request_id(), 10)
            self.assertEqual(read_mock.call_count, 2)

    def test_context_rejects_outside_paths(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "notes").mkdir()
            (root / "other.md").write_text("outside", encoding="utf-8")
            for path in ("../other.md", str(root / "other.md")):
                settings = {"ATLAS_VAULT": str(root / "notes"), "ATLAS_NOTE_BRIDGE": path}
                with patch.dict(os.environ, settings), self.assertRaises(ValueError):
                    api.atlas_context("bridge")

    def test_route_metadata(self) -> None:
        for route in api.list_agents().values():
            self.assertEqual(route["worker_runtime"], "unverified")

    def test_context_vault_size_limit_and_missing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            vault = Path(tmp)
            (vault / "reference").mkdir()
            (vault / "start.md").write_text("start ok", encoding="utf-8")
            (vault / "reference" / "progress.md").write_text("current ok", encoding="utf-8")
            with patch.dict(
                os.environ,
                {"ATLAS_VAULT": str(vault), "ATLAS_NOTE_CURRENT": "reference/progress.md"},
            ):
                data = api.atlas_context("startup")
                self.assertEqual(data["start"], "start ok")
                self.assertEqual(data["current"], "current ok")

            # Exceed 64 KiB cap.
            (vault / "start.md").write_text("x" * (api.MAX_NOTE_BYTES + 1), encoding="utf-8")
            with patch.dict(
                os.environ,
                {"ATLAS_VAULT": str(vault), "ATLAS_NOTE_CURRENT": "reference/progress.md"},
            ):
                with self.assertRaisesRegex(ValueError, "64 KiB"):
                    api.atlas_context("startup")


if __name__ == "__main__":
    unittest.main()
