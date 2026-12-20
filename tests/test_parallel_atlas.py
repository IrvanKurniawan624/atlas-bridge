import asyncio
import threading
import unittest
from unittest.mock import patch

from atlas_bridge import atlas_mcp as api


class TestParallelAtlas(unittest.IsolatedAsyncioTestCase):
    async def test_parallel_waits_do_not_block(self) -> None:
        gate = threading.Barrier(len(api.protocol.AGENTS), timeout=4)

        def fake_read(agent: str, cid: str) -> dict[str, object]:
            gate.wait()
            return {"status": "pending", "history": []}

        async def invoke(agent: str) -> None:
            result = await api.MC.call_tool(
                "wait_for_response",
                {"agent": agent, "conversation_id": api.new_request_id(), "seconds": 0},
            )
            self.assertIn("pending", str(result))

        with patch.object(api, "read", fake_read):
            await asyncio.gather(*(invoke(a) for a in api.protocol.AGENTS))

    async def test_isolated_agent_timeout(self) -> None:
        failing_agent = api.protocol.AGENTS[-1]

        def fake_read(agent: str, cid: str) -> dict[str, object]:
            if agent == failing_agent:
                raise ValueError("SSH timeout")
            return {"status": "response", "history": []}

        with patch.object(api, "read", fake_read):
            results = await asyncio.gather(
                *(
                    api.MC.call_tool(
                        "wait_for_response",
                        {"agent": a, "conversation_id": api.new_request_id(), "seconds": 0},
                    )
                    for a in api.protocol.AGENTS
                ),
                return_exceptions=True,
            )
        self.assertEqual(sum(isinstance(item, Exception) for item in results), 1)
        self.assertEqual(
            sum("response" in str(item) for item in results if not isinstance(item, Exception)),
            len(api.protocol.AGENTS) - 1,
        )


if __name__ == "__main__":
    unittest.main()
