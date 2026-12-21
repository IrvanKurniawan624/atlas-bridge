# Single-host setup

For a local evaluation use the [offline demo](../getting-started.md). For a service rehearsal use an isolated Linux machine with a user systemd manager. The controller, bridge and worker can share that machine while using separate accounts.

1. Choose a service account such as `bridge-svc` and a separate worker account such as `alpha`. Install the [native executable](../installation.md) in a stable administrator-managed location. Point the service at `atlas-bridge workers` and the worker wrapper at `atlas-bridge worker-client`. Check templates for legacy Python paths before use. Workers need read and execute access to the code only.
2. Under the service account create a private queue directory and `~/.config/atlas-bridge/service.env` with the following example values. Use a real writable absolute queue path.

```dotenv
ATLAS_AGENT_ID=atlas-client
ATLAS_AGENTS=alpha
ATLAS_QUEUE_DIR=/var/lib/atlas-bridge/queue
ATLAS_SERVER_USER=bridge-svc
ATLAS_SOCKET_NAME=atlas-bridge-v1
```

3. Set directory mode 0700 and environment file mode 0600. Adapt the [service](../../deploy/systemd/atlas-bridge.service) and [socket](../../deploy/systemd/atlas-bridge.socket) templates using [the host checklist](../operations.md). The service account's user manager must own the listening socket.
4. Install the native worker client as `atlas-worker` with the trusted worker settings described in [operations](../operations.md). Run `atlas-worker health` as alpha with the worker environment described in [the routing guide](multi-host.md). Expect endpoint `alpha` and role `worker`.
5. For an SSH rehearsal, route each connection to this test machine using the appropriate restricted key. Submit one synthetic request, claim it as alpha and verify the reply. Keep automated polling off until the [readiness checks](../worker-adapter-guide.md#readiness-checklist) pass.
