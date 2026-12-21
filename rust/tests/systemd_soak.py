"""Opt-in Linux user-systemd test. Uses a random socket and a private synthetic queue."""

import argparse
import json
import os
import pwd
import statistics
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from uuid import uuid4


def run(*args):
    return subprocess.check_output(args, text=True, timeout=15).strip()


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("--seconds", type=int, default=600)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 14400:
        parser.error("choose a duration from 1 second to 4 hours")
    binary = args.worker.resolve(strict=True)
    name = "atlas-check-" + uuid4().hex
    user = pwd.getpwuid(os.getuid()).pw_name
    service = name + ".service"
    listener = name + ".socket"

    def prop(key):
        return run("systemctl", "--user", "show", service, "-p", key, "--value")

    with tempfile.TemporaryDirectory() as folder:
        settings = dict(
            ATLAS_QUEUE_DIR=folder,
            ATLAS_SOCKET_NAME=name,
            ATLAS_SERVER_USER=user,
            ATLAS_AGENT_ID="soak-controller",
            ATLAS_AGENTS=user,
        )
        os.environ.update(settings)
        sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))
        from atlas_bridge import endpoint, protocol, worker_client

        def call(op, **kwargs):
            result = worker_client.call(dict(op=op, **kwargs))
            require(result["ok"], f"worker rejected {op}")
            return result["result"]

        def health(_):
            require(call("health")["endpoint"] == user, "wrong worker")

        def exchange():
            def controller(**query):
                return endpoint.dispatch(Path(folder), user, "atlas", query)

            event = protocol.make("cli", "sample", "synthetic", agent=user)
            cid = event["conversation_id"]
            require(controller(op="send", event=event)["status"] == "pending", "send failed")
            claim = call("claim")
            require(claim["history"] == [event], "incorrect claim")
            lease = claim["lease"]
            renew = call("renew", conversation_id=cid, lease=lease)
            require(renew["status"] == "claimed", "renewal failed")
            reply = protocol.make("cli", "reply", "done", event)
            call("reply", lease=lease, event=reply)
            row = controller(op="read", conversation_id=cid)
            require(row["history"] == [event, reply], "reply lost")

        run(
            "systemd-run",
            "--user",
            "--quiet",
            "--unit=" + name,
            "--socket-property=ListenStream=@" + name,
            "--socket-property=Backlog=16",
            "-p",
            "NoNewPrivileges=yes",
            "-p",
            "UMask=0077",
            "-p",
            "MemoryMax=128M",
            "-p",
            "TasksMax=4",
            "-p",
            f"RuntimeMaxSec={args.seconds + 180}",
            *(f"--setenv={k}={v}" for k, v in settings.items()),
            str(binary),
            "workers",
        )
        try:
            require(prop("MainPID") == "0", "service was already active")
            health(0)
            pid = int(prop("MainPID"))
            require(pid > 0, "worker did not activate")
            proc = Path(f"/proc/{pid}")

            def rss():
                return int((proc / "status").read_text().split("VmRSS:")[1].split()[0])

            def ticks():
                return sum(map(int, (proc / "stat").read_text().split()[13:15]))

            with ThreadPoolExecutor(8) as pool:
                list(pool.map(health, range(2000)))
            require(int(prop("MainPID")) == pid, "worker restarted during burst")
            start = time.monotonic()
            cpu = ticks()
            samples = [rss()]
            latencies = []
            cycles = 0
            while time.monotonic() - start < args.seconds:
                if len(latencies) % 400 == 0:
                    exchange()
                    cycles += 1
                before = time.monotonic_ns()
                require(call("peek") is False, "unexpected pending work")
                latencies.append((time.monotonic_ns() - before) / 1e6)
                if len(latencies) % 100 == 0:
                    samples.append(rss())
                time.sleep(0.05)
            samples.append(rss())
            require(int(prop("MainPID")) == pid, "worker restarted during soak")
            print(
                json.dumps(
                    dict(
                        seconds=time.monotonic() - start,
                        exchanges=cycles,
                        peeks=len(latencies),
                        rss_kib_start=samples[0],
                        rss_kib_max=max(samples),
                        rss_kib_end=samples[-1],
                        cpu_seconds=(ticks() - cpu) / os.sysconf("SC_CLK_TCK"),
                        median_ms=statistics.median(latencies),
                        p95_ms=sorted(latencies)[int(0.95 * len(latencies))],
                        cgroup_peak_bytes=prop("MemoryPeak"),
                    )
                ),
                flush=True,
            )
            time.sleep(48)
            require(prop("MainPID") == "0" and prop("Result") == "success", "bad idle exit")
            health(0)
            require(int(prop("MainPID")) not in (0, pid), "no fresh activation")
            print("Idle exit and reactivation passed")
        finally:
            run("systemctl", "--user", "stop", listener, service)


if __name__ == "__main__":
    main()
