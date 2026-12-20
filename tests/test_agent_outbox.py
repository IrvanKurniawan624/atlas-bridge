import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor

from atlas_bridge.agent_outbox import Queue


class TestAgentOutbox(unittest.TestCase):
    def setUp(self) -> None:
        self.now = 1797746400
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name
        self.new = lambda **kw: Queue(self.dir, "example", lambda: self.now, **kw)
        self.q = self.new()
        self.args = ("scheduled", "job-123", "self-improvement", "completed", self.now - 600)

    def test_lost_ack_and_restart_recovery(self) -> None:
        key = self.q.add(*self.args)
        remote: dict[str, dict[str, object]] = {}

        def publish_timeout(row: dict[str, object]) -> bool:
            self.assertEqual(set(row), {"task_id", "task", "status", "requested_by", "scope", "ts"})
            remote.setdefault(str(row["task_id"]), row)
            raise TimeoutError()

        self.assertEqual(self.q.flush(publish_timeout), 0)
        restarted = self.new()
        self.assertEqual(restarted.add(*self.args), key)
        self.assertEqual(restarted.flush(lambda row: True), 0)
        self.now += 31
        self.assertEqual(
            restarted.flush(lambda row: remote.setdefault(str(row["task_id"]), row) == row), 1
        )
        self.assertEqual(len(remote), 1)
        self.assertEqual(remote[key]["ts"], self.args[-1])
        self.assertEqual(restarted.pending(), 0)
        self.assertEqual(restarted.add(*self.args), key)
        self.assertEqual(restarted.pending(), 0)

    def test_crash_lease_expiry(self) -> None:
        self.q.add(*self.args)
        self.q._claim()
        self.now += 121
        self.assertEqual(self.new().flush(lambda row: True), 1)

    def test_concurrent_add_and_flush(self) -> None:
        with ThreadPoolExecutor(4) as workers:
            keys = list(workers.map(lambda _: self.q.add(*self.args), range(12)))
            self.assertEqual(len(set(keys)), 1)
            seen: list[dict[str, object]] = []
            sent = sum(
                workers.map(lambda _: self.q.flush(lambda x: seen.append(x) is None), range(4))
            )
            self.assertEqual(sent, 1)
            self.assertEqual(len(seen), 1)

    def test_invalid_inputs_and_metadata_conflict(self) -> None:
        for category in ("private chat text", "https://example.com", "", "not\nsafe"):
            with self.assertRaises(ValueError):
                self.q.add("atlas", "run", category, "completed", self.now)
        self.q.add(*self.args)
        with self.assertRaises(ValueError):
            self.q.add(*self.args[:-1], self.now)

    def test_bounded_flush_and_backoff(self) -> None:
        for source in ("scheduled", "telegram", "manual", "atlas"):
            self.q.add(source, *self.args[1:])
        self.assertEqual(self.q.pending(), 4)
        self.assertEqual(self.q.flush(lambda row: True, 2), 2)
        self.assertEqual(self.q.flush(lambda row: False), 0)
        self.assertEqual(self.q.pending(), 2)
        self.now += 30
        self.assertEqual(self.q.flush(lambda row: True), 2)

    def test_blocked_status_mapping_opt_in(self) -> None:
        mapped = Queue(self.dir, "mapped", lambda: self.now, blocked_as_failed=True)
        mapped.add("atlas", "run-b", "sync", "blocked", self.now)
        captured: list[dict[str, object]] = []
        mapped.flush(lambda row: captured.append(row) is None)
        self.assertEqual(captured[0]["status"], "failed")
        self.assertEqual(captured[0]["task"], "sync (blocked)")


if __name__ == "__main__":
    unittest.main()
