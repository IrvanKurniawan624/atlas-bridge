# Contributing

Start with the [offline example](docs/getting-started.md). For a change to delivery semantics, describe what the sender and receiver each observe if a process stops halfway through.

## Local checks

Build new features in Rust. From `rust/`, run `cargo fmt --check`, `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`. Set `PYTHON=python3` on Unix if needed for the interoperability suite. See [verification](rust/README.md#verification) and [the peer walkthrough](docs/peers.md).

For the legacy package and interoperability fixtures, activate a Python 3.11+ virtual environment and run these checks from the project root.

```bash
python -m pip install -e ".[dev,mcp]"
python -m ruff format --check install.py src tests examples
python -m ruff check install.py src tests examples
python -m pytest
python examples/demo.py echo
atlas-bridge-verify --mode local
python -m build
```

Use a fresh shell without deployment settings. The Linux test exercises an abstract Unix socket with a temporary queue and skips on other platforms. See [the workflow](.github/workflows/ci.yml) for the Python matrix.

## Pull requests

- Keep each change focused. Include a regression test and update any affected commands, defaults and diagrams.
- Use synthetic identities, temporary storage and fake transports. Avoid live queues, external messaging, private keys and raw conversations.
- Document protocol compatibility, state migration and rollback when relevant. Identify checks you could not run.
- Review staged files and scan for secrets before pushing. Follow the [code of conduct](CODE_OF_CONDUCT.md) and [security reporting process](SECURITY.md).

Contributions to this project are provided under the [MIT license](LICENSE).
