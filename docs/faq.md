# Frequently asked questions

### Do I need Python?

New Rust installations can run the controller, peer inboxes and worker tools without Python. The legacy installer, example scripts and interoperability tests still use Python. Keep the old environment while client profiles, service definitions or rollback procedures depend on it.

### Do I need a model or an API key?

No. Run `atlas-bridge connect doctor` or [try a local handoff](peers.md) offline. A model is one possible worker implementation.

### Can I use Windows?

Yes for the offline demos and controller. The deployed worker socket and its local client require Linux. A remote worker can invoke the adapter over SSH.

### Is a successful send proof the agent saw it?

A pending receipt confirms storage. A claim indicates lease ownership. Read the conversation for a response or failure.

### Can a task run twice?

Yes. A worker might perform an action and lose its lease before saving the reply. Deduplicate effects by task ID and reconcile uncertain outcomes.

### Can I change the queue location?

Set the same absolute `ATLAS_QUEUE_DIR` on every bridge-side process that reads or writes the queue. Use local storage with reliable locking and atomic replacement. See [configuration](configuration.md).

### Does the worker need access to all messages?

A worker account can claim work for its own identity. Your watcher chooses which parts of the claimed thread reach the model. Review [data visibility](security.md#data-visibility).
