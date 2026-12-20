"""Native client registration without real profiles or SSH."""

import asyncio
import json
import subprocess
import sys
from unittest.mock import AsyncMock, patch

import pytest

from atlas_bridge import atlas_mcp as api
from atlas_bridge import connect, protocol


def server(client="codex"):
    return connect.Server(
        client,
        "atlas-demo",
        {"ATLAS_AGENT_ID": "atlas-client", "ATLAS_AGENTS": "alpha,beta", "ATLAS_RUNTIME": client},
        True,
    )


def test_full_stdio_demo():
    asyncio.run(connect.check_server(server()))


def test_no_live_resources(tmp_path, monkeypatch):
    monkeypatch.setattr(api, "_demo", api.EchoSession(tmp_path / "test"))
    monkeypatch.setenv("ATLAS_QUEUE_DIR", str(tmp_path / "other"))
    with (
        patch.object(api, "get_vault_root", side_effect=AssertionError),
        patch.object(api.subprocess, "run", side_effect=AssertionError),
    ):
        assert "demo" in api.atlas_context()
        agent = protocol.AGENTS[0]
        assert api.list_agents(True)[agent]["worker_runtime"] == "demo-echo"
        uid = api.new_request_id()
        row = api.send_request(agent, "example", "ping", uid)
        assert row["status"] == "response"
        assert api.send_request(agent, "example", "ping", uid)["duplicate"]
        cid = row["conversation_id"]
        api.handover(agent, cid, "again", "pong", api.new_request_id())
        history = api.read_conversation(agent, cid)["history"]
        assert [e["body"] for e in history] == ["ping", "ping", "pong", "pong"]
        assert not (tmp_path / "other").exists()


def test_preview_never_calls_cli():
    with (
        patch.object(connect, "native_run") as native,
        patch.object(connect, "check_server", new_callable=AsyncMock) as verify,
    ):
        connect.main(["both"])
        native.assert_not_called()
        plans = [c.args[0] for c in verify.await_args_list]
        assert [s.env["ATLAS_RUNTIME"] for s in plans] == ["codex", "claude-code"]
        assert all(s.demo for s in plans)


def test_codex_safeguards():
    cfg = server()
    for code, output, err in [(0, "{}", ""), (1, "", "permission error")]:
        with (
            patch.object(
                connect,
                "native_run",
                return_value=subprocess.CompletedProcess([], code, output, err),
            ) as run,
            pytest.raises(ValueError),
        ):
            connect.register(cfg, "codex")
        run.assert_called_once()
    old = {
        "enabled": True,
        "transport": {"type": "stdio", "args": cfg.args, "command": sys.executable, "env": cfg.env},
    }
    with patch.object(
        connect, "native_run", return_value=subprocess.CompletedProcess([], 0, json.dumps(old), "")
    ) as run:
        connect.register(cfg, "codex")
        run.assert_called_once()


def test_native_commands():
    cfg = server()
    missing = subprocess.CompletedProcess(
        [], 1, "", "Error: No MCP server named 'atlas-demo' found."
    )
    with patch.object(
        connect, "native_run", side_effect=[missing, subprocess.CompletedProcess([], 0)]
    ) as run:
        connect.register(cfg, "codex")
        cmd = run.call_args.args[0]
        assert cmd[:4] == ["codex", "mcp", "add", "atlas-demo"]
        assert cmd[-5:] == [sys.executable, "-I", "-m", "atlas_bridge.atlas_mcp", "--demo"]
    claude = server("claude")
    assert claude.command("claude")[:8] == [
        "claude",
        "mcp",
        "add",
        "--scope",
        "local",
        "--transport",
        "stdio",
        "atlas-demo",
    ]
    with (
        patch.object(connect, "native_run", return_value=subprocess.CompletedProcess([], 1)) as run,
        pytest.raises(ValueError),
    ):
        connect.register(claude, "claude")
    run.assert_called_once()


@pytest.mark.parametrize(
    "opts", [["--target", "user@host"], ["--agents", "alpha"], ["--name", "bad name"], ["--app"]]
)
def test_reject_invalid_args(opts):
    with patch.object(connect, "native_run") as run, pytest.raises(SystemExit):
        connect.main(["both", *opts])
    run.assert_not_called()


def test_missing_cli_stops_before_writes():
    with (
        patch.object(connect, "executable", side_effect=["codex", None]),
        patch.object(connect, "register") as add,
        patch.object(connect, "check_server", new_callable=AsyncMock),
        pytest.raises(SystemExit),
    ):
        connect.main(["both", "--apply"])
    add.assert_not_called()


def test_enrolled_profile(tmp_path):
    key = tmp_path / "sample identity"
    key.touch()
    with patch.object(connect, "check_server", new_callable=AsyncMock) as verify:
        connect.main(
            [
                "claude",
                "--target",
                "acct@host.example",
                "--identity",
                str(key),
                "--agents",
                "alpha,beta",
            ]
        )
        cfg = verify.await_args.args[0]
        assert cfg.name == "atlas-core" and "--demo" not in cfg.args
        assert "ATLAS_SSH_KEY=" + str(key) in cfg.command("claude")
        assert cfg.env["ATLAS_RUNTIME"] == "claude-code"
