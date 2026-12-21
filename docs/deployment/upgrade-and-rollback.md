# Upgrade and rollback rehearsal

Record the installed Rust binary versions or commit, executable paths, any legacy Python interpreter, service and socket templates, worker command, identity mapping and queue location. Preserve working binaries, any legacy wheel and private settings outside the repository. Keep the Python runtime until you have checked every client registration, worker wrapper and service launcher and tested rollback without it.

| Stage | Evidence to collect |
| --- | --- |
| Quiesce | Pause senders and watchers. Confirm no active claims or in-flight replies remain. |
| Snapshot | Back up the queue, adapter state, outbox databases and configuration together while writers are stopped. |
| Rehearse | Install the candidate into a separate environment. Use synthetic data, a distinct socket name and a separate queue. Test send, claim, renewal, reply, read and duplicate delivery. |
| Switch | Follow the [operations guide](../operations.md). Verify peer identities and one complete synthetic exchange before resuming traffic. |
| Recover | If identity, lease recovery or reply validation fails, pause new work. Restore the prior executable and settings. Reconcile work accepted since the snapshot before restoring any queue data. |

Never run both versions against the same live state during a rehearsal. Rolling back code and rewinding stored conversations have different consequences. Replaying completed jobs can repeat external actions.
