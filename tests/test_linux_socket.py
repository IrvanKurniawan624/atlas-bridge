"""Use a real listener and kernel peer credentials without installing service units."""

import os
import socket
import subprocess
import sys
from uuid import uuid4

import pytest

from atlas_bridge import endpoint, protocol, worker_client


@pytest.mark.linux_only
@pytest.mark.skipif(sys.platform != "linux", reason="requires Linux abstract sockets")
def test_socket_worker(tmp_path, monkeypatch):
    import pwd

    user = pwd.getpwuid(os.getuid()).pw_name
    name = "atlas-test-" + uuid4().hex
    monkeypatch.setenv("ATLAS_SOCKET_NAME", name)
    monkeypatch.setenv("ATLAS_SERVER_USER", user)
    monkeypatch.setenv("ATLAS_AGENTS", user)
    monkeypatch.setenv("ATLAS_QUEUE_DIR", str(tmp_path))
    monkeypatch.setattr(protocol, "AGENTS", (user,))
    bootstrap = """
import os,sys
os.dup2(int(sys.argv[1]),3)
os.environ.update(LISTEN_PID=str(os.getpid()), LISTEN_FDS="1")
from atlas_bridge import workers
workers.main()
"""
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener:
        listener.bind("\0" + name)
        listener.listen()
        fd = listener.fileno()
        with subprocess.Popen([sys.executable, "-c", bootstrap, str(fd)], pass_fds=(fd,)) as server:
            try:
                call = worker_client.call
                assert call({"op": "health"})["result"]["endpoint"] == user
                assert call({"op": "list"})["ok"] is False
                event = protocol.make("fixture", "test", "hello", agent=user)
                endpoint.dispatch(tmp_path, user, "atlas", {"op": "send", "event": event})
                claim = call({"op": "claim"})["result"]
                assert claim["history"] == [event]
                reply = protocol.make("fixture", "test", "ok", event)
                result = call({"op": "reply", "event": reply, "lease": claim["lease"]})
                assert result["result"]["status"] == "response"
                wrong = "nobody" if os.getuid() == 0 else "root"
                monkeypatch.setenv("ATLAS_SERVER_USER", wrong)
                with pytest.raises(RuntimeError, match="unexpected server UID"):
                    call({"op": "health"})
            finally:
                server.terminate()
                server.wait(timeout=5)
