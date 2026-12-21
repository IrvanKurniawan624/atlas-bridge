# Operations Guide

> No deployment scripts are executed automatically by this repository or its CI workflow. Perform every step below explicitly with appropriate authorization.

## Deployment Overview

### 1. Bridge Host (Linux + systemd)

1. Create a dedicated non-root service account (`ATLAS_SERVER_USER`) and one isolated Unix account per worker agent ID.
2. Build the [Rust executable](installation.md) and place it under a stable, administrator-owned directory such as `/opt/atlas-bridge/bin`.
3. Create a private environment file (`chmod 600`) based on [config/atlas-bridge.env.example](../config/atlas-bridge.env.example) defining `ATLAS_AGENT_ID`, `ATLAS_AGENTS`, `ATLAS_QUEUE_DIR`, `ATLAS_SOCKET_NAME`, and `ATLAS_SERVER_USER`.
4. Ensure `ATLAS_QUEUE_DIR` is local storage owned by the service account with mode `0700`.
5. Adapt placeholder paths in [deploy/systemd/atlas-bridge.socket](../deploy/systemd/atlas-bridge.socket) and [deploy/systemd/atlas-bridge.service](../deploy/systemd/atlas-bridge.service) and install both as user units under the service account. The checked-in service template is for legacy Python deployments. For Rust, replace its ExecStart line with `ExecStart=/opt/atlas-bridge/bin/atlas-bridge workers` and drop `Environment=PYTHONUNBUFFERED=1`. The socket creator UID must match `ATLAS_SERVER_USER`. The service requires `~/.config/atlas-bridge/service.env` under that account. Changing `ATLAS_SOCKET_NAME` also requires editing `ListenStream`.
   Create an administrator-owned symlink named `/usr/local/bin/atlas-worker` pointing to the installed `atlas-bridge` executable. This name selects `worker-client` automatically. The [Python wrapper](../deploy/bin/atlas-worker) is for legacy deployments. Worker accounts need read and execute access. Reserve write access for the installer.
6. Configure forced SSH commands (`command="..."`, `no-port-forwarding`, `no-X11-forwarding`, `no-agent-forwarding`, `no-pty`):
   - MCP controller keys execute `atlas-bridge gateway` with the bridge environment file loaded.
   - CLI keys use a separate forced endpoint for each agent, for example `atlas-bridge endpoint alpha atlas --queue-dir /var/lib/atlas-bridge/queue`. See [routing examples](deployment/multi-host.md).
   - Worker agent keys execute `/usr/local/bin/atlas-worker` with `ATLAS_SERVER_USER`, `ATLAS_AGENTS`, and `ATLAS_SOCKET_NAME` supplied by a trusted launcher. The wrapper does not load the service environment file.
7. Verify socket activation from each worker account using `atlas-worker health` and confirm the returned `endpoint` matches that account.

### 2. Worker Runtime

1. Install `atlas-bridge` on the worker machine and use its `adapter` command.
2. Configure a dedicated SSH alias and strict `known_hosts` for the worker account. Set `ATLAS_WORKER_SSH_CONFIG` to an absolute path only when the watcher's home differs from the SSH config location.
3. Follow [worker-adapter-guide.md](worker-adapter-guide.md) to verify `health`, `peek`, and idle gating before enabling any hook.

### 3. Controller Device

1. Install the [native executable](installation.md). Run `atlas-bridge connect doctor`.
2. Enroll a device-specific SSH key (`ATLAS_SSH_KEY`). Never share keys across devices.
3. Preview MCP configuration changes safely with dry-run mode:
   ```bash
   atlas-bridge register --format json --config /path/to/mcp_config.json --runtime desktop
   ```
   Review the proposed server entry before adding `--apply`.

See the [upgrade rehearsal](deployment/upgrade-and-rollback.md) before making changes.

## Upgrade Procedure

1. Pause outbound controller automation and wait for active `claimed` tasks to settle (or expire past 120s).
2. Back up the queue directory (`ATLAS_QUEUE_DIR`), adapter state directories, and configuration files to private storage outside the repository.
3. Stage a separate copy of the new executable. Run `atlas-bridge verify --mode local` and `atlas-bridge connect doctor` in isolation. Rehearse the service switch and rollback on a private test socket before changing the live service.
4. Test `health` from the controller and each worker account before resuming traffic.

## Rollback Procedure

1. Disable the worker adapter hook branch first so higher-priority human channels remain unaffected.
2. Stop only `atlas-bridge.socket` / `atlas-bridge.service` if rolling back the bridge host.
3. Restore the previous binaries and settings. For a Python rollback, restore the previous virtual environment and its launch commands.
4. Do **not** delete queue JSON files or reset adapter state blindly—preserve pending/unconfirmed records for reconciliation.

## Safe Recovery

| Situation | Recovery Action |
| --- | --- |
| Controller `send` timed out | Call `read_conversation` with the returned/derived `conversation_id`, or retry with the exact same `request_id`. Never mint a new ID first. |
| Worker crashed mid-task | Wait for the 120s lease to expire (or confirm the old worker exited). A subsequent `claim` issues a new lease token and invalidates the old one. |
| Worker `reply` timed out | Retry with the exact same `conversation_id`, `task_id`, `summary`, and `body`. Local state enforces payload consistency until confirmed. |
| Outbox delivery failed | Events stay in SQLite with exponential backoff (30s to 900s). Flush again from an independent timer once the receiver recovers. |
| Corrupt queue JSON | Stop queue mutations for that agent, copy the corrupt file aside for inspection, and validate JSON before restoring. |
| Stale `.lock` error in adapter | Confirm no other adapter process is running for that agent; advisory locks release automatically when the owning process exits. |
