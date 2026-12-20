"""Exercise real CLI and MCP serializers against their distinct stdin endpoints."""

import io
import json
import os
import subprocess
from contextlib import redirect_stdout
from unittest.mock import patch

from atlas_bridge import atlas_mcp, client, endpoint, gateway, protocol


def test_controller_routes(tmp_path, monkeypatch):
    agent = protocol.AGENTS[0]
    key = tmp_path / "fixture"
    key.touch()
    monkeypatch.setenv("ATLAS_SSH_KEY", str(key))
    monkeypatch.setenv("ATLAS_SSH_TARGET", "fixture.example.test")
    monkeypatch.setenv("ATLAS_QUEUE_DIR", str(tmp_path / "queue"))
    requests = []

    def transport(args, **kwargs):
        raw = kwargs["input"]
        is_cli = isinstance(raw, str)
        data = raw.encode() if is_cli else raw
        requests.append(json.loads(data))
        output = io.StringIO()
        with (
            patch("sys.stdin", io.TextIOWrapper(io.BytesIO(data))),
            redirect_stdout(output),
            patch.object(os, "umask"),
            patch.object(gateway.signal, "alarm", create=True),
        ):
            if is_cli:
                endpoint.serve(agent, "atlas")
            else:
                gateway.main()
        text = output.getvalue()
        return subprocess.CompletedProcess(args, 0, text if is_cli else text.encode())

    with patch.object(subprocess, "run", side_effect=transport):
        query = {"op": "list"}
        assert client.call(agent, query) == []
        assert atlas_mcp.call(agent, query) == []
        assert requests == [query, {"agent": agent, "request": query}]
