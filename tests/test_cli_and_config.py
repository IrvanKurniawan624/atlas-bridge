import io
import json
import os
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

from atlas_bridge import client, config, gateway, protocol, register, verify


class TestConfigAndCli(unittest.TestCase):
    def test_config_validation_and_defaults(self) -> None:
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(config.get_controller_id(), config.DEFAULT_CONTROLLER_ID)
            self.assertEqual(config.get_agents(), config.DEFAULT_AGENTS)
            with self.assertRaises(ValueError):
                config.get_server_user()
            with self.assertRaises(ValueError):
                config.get_ssh_target()
            with self.assertRaises(ValueError):
                config.get_vault_root()

        with patch.dict(os.environ, {"ATLAS_AGENTS": "one,one"}):
            with self.assertRaises(ValueError):
                config.get_agents()

        with patch.dict(os.environ, {"ATLAS_AGENTS": "BAD!"}):
            with self.assertRaises(ValueError):
                config.get_agents()

        with patch.dict(os.environ, {"ATLAS_PEEK_INTERVALS": "alpha:60,beta:15"}):
            self.assertEqual(config.get_peek_interval("alpha"), 60)
            self.assertEqual(config.get_peek_interval("beta"), 15)
            self.assertEqual(config.get_peek_interval("gamma"), 30)

        with patch.dict(os.environ, {"ATLAS_OUTBOX_BLOCKED_AS_FAILED_AGENTS": "delta"}):
            self.assertEqual(config.get_blocked_as_failed_agents(), frozenset({"delta"}))

        with patch.dict(os.environ, {"ATLAS_WORKER_COMMAND": "relative/path"}):
            with self.assertRaises(ValueError):
                config.get_worker_command()

    def test_prefix_override_validated_before_transport(self) -> None:
        with patch.object(client.subprocess, "run") as run:
            for prefix in ("-bad", "two words"):
                with self.assertRaises(ValueError):
                    client.call(protocol.AGENTS[0], {"op": "list"}, alias_prefix=prefix)
            run.assert_not_called()

    def test_client_prepare_and_send_with_mock_ssh(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            event_file = Path(tmp) / "event.json"
            prepared = client.run_cli(
                [
                    protocol.AGENTS[0],
                    "prepare",
                    "--runtime",
                    "cli",
                    "--summary",
                    "Synthetic",
                    "--body",
                    "Test body",
                    "--event",
                    str(event_file),
                ]
            )
            self.assertTrue(event_file.exists())
            self.assertIn("conversation_id", prepared)

            # Exclusive create prevents overwriting saved event.
            with self.assertRaises(FileExistsError):
                client.run_cli(
                    [
                        protocol.AGENTS[0],
                        "prepare",
                        "--runtime",
                        "cli",
                        "--summary",
                        "Synthetic",
                        "--body",
                        "Test body",
                        "--event",
                        str(event_file),
                    ]
                )

            ok = subprocess.CompletedProcess(
                [],
                0,
                json.dumps({"ok": True, "result": {"status": "pending", "duplicate": False}}),
                "",
            )
            with patch.object(client.subprocess, "run", return_value=ok) as run_mock:
                sent = client.run_cli([protocol.AGENTS[0], "send", "--event", str(event_file)])
                self.assertEqual(sent["status"], "pending")
                self.assertIn("StrictHostKeyChecking=yes", run_mock.call_args.args[0])

            # Wrong target agent rejected locally before invoking SSH.
            with self.assertRaisesRegex(ValueError, "wrong agent"):
                client.run_cli([protocol.AGENTS[1], "send", "--event", str(event_file)])

    def test_register_dry_run_and_apply_with_backup(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            toml_path = Path(tmp) / "config.toml"
            toml_path.write_text('[general]\nmode = "test"\n', encoding="utf-8")
            block = register.render_toml_block("atlas", "/usr/bin/python3", "cli", {})

            self.assertTrue(register.update_toml_config(toml_path, "atlas", block, apply=False))
            self.assertNotIn(
                "atlas", tomllib.loads(toml_path.read_text(encoding="utf-8")).get("mcp_servers", {})
            )

            self.assertTrue(register.update_toml_config(toml_path, "atlas", block, apply=True))
            self.assertTrue(toml_path.with_suffix(".toml.bak").exists())
            self.assertFalse(register.update_toml_config(toml_path, "atlas", block, apply=True))

            json_path = Path(tmp) / "mcp.json"
            json_path.write_text('{"mcpServers": {}}', encoding="utf-8")
            entry = register.build_json_entry(
                "/usr/bin/python3", "desktop", {"ATLAS_RUNTIME": "desktop"}
            )
            self.assertTrue(register.update_json_config(json_path, "atlas", entry, apply=False))
            self.assertEqual(json.loads(json_path.read_text(encoding="utf-8"))["mcpServers"], {})
            self.assertTrue(register.update_json_config(json_path, "atlas", entry, apply=True))
            self.assertTrue(json_path.with_suffix(".json.bak").exists())
            self.assertFalse(register.update_json_config(json_path, "atlas", entry, apply=True))

    def test_gateway_rejects_ssh_original_command_and_bad_envelope(self) -> None:
        with patch.dict(os.environ, {"SSH_ORIGINAL_COMMAND": "id"}):
            with patch("sys.stdout", new_callable=io.StringIO) as out:
                with self.assertRaises(SystemExit) as exc:
                    gateway.main()
                self.assertEqual(exc.exception.code, 1)
                self.assertFalse(json.loads(out.getvalue())["ok"])

        with (
            patch.dict(os.environ, {}, clear=False),
            patch("sys.stdin", io.TextIOWrapper(io.BytesIO(b'{"wrong": true}\n'))),
            patch("sys.stdout", new_callable=io.StringIO) as out,
        ):
            os.environ.pop("SSH_ORIGINAL_COMMAND", None)
            with self.assertRaises(SystemExit) as exc:
                gateway.main()
            self.assertEqual(exc.exception.code, 1)
            self.assertFalse(json.loads(out.getvalue())["ok"])

    def test_verify_local_smoke(self) -> None:
        verified = verify.verify_local()
        self.assertEqual(verified, list(protocol.AGENTS))

    def test_optimized_verification_checks_cancel(self) -> None:
        code = """
from unittest.mock import patch
from atlas_bridge import verify
with patch("atlas_bridge.atlas_mcp.cancel_task", return_value={"status": "pending"}):
    try:
        verify.verify_local()
    except ValueError as exc:
        if str(exc) != "cancel failed":
            raise
    else:
        raise RuntimeError("missed failed cancellation")
"""
        subprocess.run([sys.executable, "-O", "-c", code], check=True, timeout=30)

    def test_verify_rejects_wrong_tools_with_correct_count(self) -> None:
        names = sorted(verify.EXPECTED_TOOLS)
        verify.check_tools(names)
        names[-1] = "other_tool"
        with self.assertRaises(ValueError):
            verify.check_tools(names)

    def test_cli_help_flags(self) -> None:
        for mod in ("client", "endpoint", "worker_adapter", "register", "verify", "worker_client"):
            res = subprocess.run(
                [sys.executable, "-m", f"atlas_bridge.{mod}", "--help"],
                capture_output=True,
                text=True,
                timeout=10,
            )
            self.assertEqual(res.returncode, 0, f"{mod} --help failed: {res.stderr}")
            self.assertIn("usage:", res.stdout.lower())


if __name__ == "__main__":
    unittest.main()
