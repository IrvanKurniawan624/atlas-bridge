# Write a worker

Start with `python examples/demo.py custom`. Its handler is an ordinary function.

```python
def count_words(body):
    return f"{len(body.split())} words"
```

For a real worker, your application runs a watcher. Use [the adapter commands](../worker-adapter-guide.md) to exchange JSON with it. Keep the SSH identity and lease state outside the model process.

1. Check human priority and capacity before polling, then recheck immediately before claiming. A busy worker should return without taking a lease.
2. Read the latest request from `history[-1]`. Record the conversation and task IDs. Forward only the necessary text to the handler.
3. Use the task ID to deduplicate external actions. Renew about every 45 seconds while working. Stop side effects if ownership becomes uncertain.
4. Serialize the result as one line, for example `{"summary":"Word count","body":"4 words"}`. Send it via reply stdin. Use `--failed` for terminal failure.
5. Keep the same reply if acknowledgement is lost. Inspect the conversation before deciding whether to retry.

The bridge validates message fields. The worker application decides which actions are permitted. A request body cannot authorize access to credentials or local tools.
