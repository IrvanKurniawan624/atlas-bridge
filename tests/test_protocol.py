import json
import unittest
from datetime import timedelta

from atlas_bridge.protocol import AGENTS, ATLAS, make, receive, utc, validate


class TestProtocol(unittest.TestCase):
    def setUp(self) -> None:
        self.req = make("cli", "Test", "Synthetic request")
        self.rep = make("worker", "Test", "Synthetic response", self.req)

    def test_handover_round_trip(self) -> None:
        history = []
        follow = make("desktop", "Test", "Resume", self.rep, "handover")
        for event in (self.req, self.rep, follow):
            cloned = json.loads(json.dumps(event))
            self.assertTrue(receive(history, cloned, event["source"]))
        self.assertEqual(history[2]["parent_task_id"], self.req["task_id"])
        self.assertEqual(history[2]["type"], "handover")

    def test_replay_and_conflict(self) -> None:
        self.assertFalse(receive([self.req], self.req, ATLAS))
        with self.assertRaises(ValueError):
            receive([self.req], {**self.req, "body": "Changed"}, ATLAS)

    def test_sender_mismatch_rejected(self) -> None:
        for sender in ("untrusted", AGENTS[0]):
            with self.assertRaises(ValueError):
                receive([], self.req, sender)

    def test_extra_permission_field_rejected(self) -> None:
        with self.assertRaises(ValueError):
            receive([], {**self.req, "approved": True}, ATLAS)

    def test_expiry_and_clock_skew(self) -> None:
        with self.assertRaises(ValueError):
            receive([], self.req, ATLAS, utc() + timedelta(hours=3))
        future = utc() + timedelta(seconds=60)
        with self.assertRaises(ValueError):
            validate({**self.req, "created_at": future.isoformat()}, ATLAS)

    def test_turn_limit_enforced(self) -> None:
        current = self.req
        for _ in range(5):
            current = make("test", "Test", "Follow-up", current)
        with self.assertRaises(ValueError):
            make("test", "Test", "Follow-up", current)

    def test_out_of_order_and_wrong_thread(self) -> None:
        with self.assertRaises(ValueError):
            receive([], self.rep, AGENTS[0])
        other = make("other", "Other", "Other")
        with self.assertRaises(ValueError):
            receive([other], self.rep, AGENTS[0])

    def test_oversize_and_nul_bytes(self) -> None:
        with self.assertRaises(ValueError):
            make("test", "Test", "a" * 8193)
        with self.assertRaises(ValueError):
            make("test", "Test", "€" * 3000)  # 9000 UTF-8 bytes
        with self.assertRaises(ValueError):
            make("test", "s" * 241, "ok")
        with self.assertRaises(ValueError):
            make("test", "ok", "bad\x00body")
        with self.assertRaises(ValueError):
            make("test", "   ", "ok")

    def test_concurrent_follow_up_rejected(self) -> None:
        c = make("client-a", "Resume", "resume", self.rep)
        d = make("client-b", "Resume", "resume", self.rep)
        with self.assertRaises(ValueError):
            receive([self.req, self.rep, c], d, ATLAS)

    def test_failed_event_stops_conversation(self) -> None:
        failed = make("worker", "Error", "Task failed", self.req, "failed")
        with self.assertRaises(ValueError):
            make("cli", "Retry", "continue", failed)
        with self.assertRaises(ValueError):
            receive([self.req, failed], make("cli", "Retry", "x", self.rep), ATLAS)

    def test_non_canonical_uuid_and_missing_timezone(self) -> None:
        with self.assertRaises(ValueError):
            validate({**self.req, "event_id": self.req["event_id"].upper()}, ATLAS)
        naive = utc().replace(tzinfo=None).isoformat()
        with self.assertRaises(ValueError):
            validate({**self.req, "created_at": naive}, ATLAS)

    def test_bool_version_or_turn_rejected(self) -> None:
        with self.assertRaises(ValueError):
            validate({**self.req, "version": True}, ATLAS)
        with self.assertRaises(ValueError):
            validate({**self.req, "turn": True}, ATLAS)

    def test_cannot_change_recipient(self) -> None:
        with self.assertRaises(ValueError):
            make("cli", "Swap", "nope", self.rep, agent=AGENTS[1])

    def test_custom_controller_and_agents_override(self) -> None:
        ev = make(
            "cli",
            "Custom",
            "Body",
            agent="omega",
            controller="ctrl",
            agents=("omega",),
        )
        self.assertEqual(ev["source"], "ctrl")
        self.assertEqual(ev["target_agent"], "omega")
        self.assertTrue(receive([], ev, "ctrl", controller="ctrl", agents=("omega",)))


if __name__ == "__main__":
    unittest.main()
