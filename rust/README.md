# Rust protocol prototype

This unpublished library implements event construction, validation and
in-memory conversation updates. It has no listener, queue or client integration.
The caller supplies trusted controller and agent IDs, an independently
authenticated sender to receive, a UTC clock and previously validated history.

From this directory, with stable Rust and Python 3.11+ on PATH, run

```sh
cargo fmt --check
cargo test --locked -- --nocapture
cargo clippy --locked --all-targets -- -D warnings
```

Set `PYTHON` to the interpreter executable if it isn't named `python`.
The integration test uses the sibling Python source and synthetic events only.
It checks a Rust conversation in Python and compares Python's acceptance,
retry and rejection decisions with Rust. Errors are compared by outcome,
not by text.

## Open compatibility checks

The Rust parser uses RFC 3339. Python accepts additional ISO 8601 forms,
and the parsers differ on fractional precision and leap seconds. Test those
edges before replacing a reader. Rust also rejects duplicate JSON keys when
deserializing directly into an event. Test raw transport inputs separately.
See the [migration plan](../ROADMAP.md) for the remaining work.
