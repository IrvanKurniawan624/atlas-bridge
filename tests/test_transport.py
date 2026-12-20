import os
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from atlas_bridge import worker_adapter as adapter


class TestTransport(unittest.TestCase):
    def setUp(self) -> None:
        self.ok = subprocess.CompletedProcess([], 0, b'{"ok":true,"result":123}', b"")
        self.drop = subprocess.CompletedProcess([], 255, b"", b"Connection reset by peer")
        self.timeout = subprocess.TimeoutExpired("ssh", 8)

    def _call(self, op: str, results: list[object], host: str = "test-host") -> object:
        with (
            patch.object(adapter.subprocess, "run", side_effect=results) as run_mock,
            patch.object(adapter.time, "sleep") as sleep_mock,
        ):
            self.run_mock = run_mock
            self.sleep_mock = sleep_mock
            return adapter.invoke(host, {"op": op})

    def test_retry_for_non_mutating_ops(self) -> None:
        for op in ("peek", "renew", "health"):
            for failure in (self.drop, self.timeout):
                self.assertEqual(self._call(op, [failure, self.ok]), 123)
                self.assertEqual(self.run_mock.call_count, 2)
                self.sleep_mock.assert_called_once_with(adapter.RETRY_DELAY_SECONDS)

    def test_no_retry_for_mutating_ops(self) -> None:
        for op in ("claim", "reply"):
            for failure in (self.drop, self.timeout):
                with self.assertRaises((RuntimeError, subprocess.TimeoutExpired)):
                    self._call(op, [failure, self.ok])
                self.assertEqual(self.run_mock.call_count, 1)

    def test_terminal_errors_do_not_retry(self) -> None:
        for error in (
            b"Permission denied",
            b"Host key verification failed",
            b"bad configuration option",
        ):
            with self.assertRaises(RuntimeError):
                self._call("peek", [subprocess.CompletedProcess([], 255, b"", error)])
            self.assertEqual(self.run_mock.call_count, 1)

    def test_retry_bound_and_timeout_budget(self) -> None:
        with self.assertRaises(subprocess.TimeoutExpired):
            self._call("peek", [self.timeout, self.timeout, self.ok])
        self.assertEqual(self.run_mock.call_count, 2)
        total = sum(c.kwargs["timeout"] for c in self.run_mock.call_args_list) + 0.8
        self.assertLess(total, 20)

    def test_ssh_config_and_strict_host_key(self) -> None:
        with tempfile.NamedTemporaryFile(delete=False) as cfg:
            cfg_name = cfg.name
        try:
            with patch.dict(os.environ, {"ATLAS_WORKER_SSH_CONFIG": cfg_name}):
                self._call("health", [self.ok])
                args = self.run_mock.call_args.args[0]
                self.assertEqual(args[args.index("-F") + 1], cfg_name)
                self.assertIn("StrictHostKeyChecking=yes", args)
        finally:
            os.unlink(cfg_name)

    def test_invalid_host_rejected(self) -> None:
        for bad_host in ("", "-oProxyCommand=bad", "host;id", "host space"):
            with self.assertRaises(ValueError):
                self._call("health", [self.ok], host=bad_host)


if __name__ == "__main__":
    unittest.main()
