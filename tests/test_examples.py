import runpy
import subprocess
import sys
from pathlib import Path
from unittest.mock import patch

import pytest

DEMO = Path(__file__).resolve().parents[1] / "examples" / "demo.py"


@pytest.mark.parametrize(
    ("scenario", "expected"),
    [
        ("echo", "alpha | response | Hello from Atlas Bridge"),
        ("custom", "alpha | response | 4 words"),
        ("multi", "beta | response | 4 words"),
        ("telegram", "deferred for human message"),
        ("local-llm", "Simulated model reply"),
        ("mcp", "10 tools"),
    ],
)
def test_demo(scenario, expected):
    result = subprocess.run(
        [sys.executable, str(DEMO), scenario],
        capture_output=True,
        text=True,
        timeout=30,
        check=True,
    )
    assert expected in result.stdout
    if scenario == "telegram":
        assert "claimed" not in result.stdout


def test_local_model_transport():
    with patch("http.client.HTTPConnection") as factory:
        demo = runpy.run_path(str(DEMO))
        conn = factory.return_value
        response = conn.getresponse.return_value
        response.status = 200
        response.read.return_value = b'{"choices":[{"message":{"content":"answer"}}]}'
        assert demo["local_reply"]("query", "sample") == "answer"
        factory.assert_called_once_with("127.0.0.1", 11434, timeout=30)
        assert conn.request.call_args.args[:2] == ("POST", "/v1/chat/completions")
        conn.close.assert_called_once()
