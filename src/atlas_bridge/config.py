"""Centralized environment-based configuration for Atlas Bridge.

Importing this module performs no filesystem writes, network access, or subprocess calls.
"""

from __future__ import annotations

import os
import re
from pathlib import Path

AGENT_ID_RE = re.compile(r"^[a-z][a-z0-9_-]{0,31}$")
DEFAULT_CONTROLLER_ID = "atlas-client"
DEFAULT_AGENTS: tuple[str, ...] = ("alpha", "beta", "gamma", "delta")
DEFAULT_RUNTIME = "cli"
DEFAULT_SOCKET_NAME = "atlas-bridge-v1"
DEFAULT_WORKER_COMMAND = "/usr/local/bin/atlas-worker"
DEFAULT_SSH_ALIAS_PREFIX = "atlas-"
DEFAULT_PEEK_INTERVAL = 30
DEFAULT_LEASE_TTL = 120


def validate_agent_id(value: str, label: str = "agent ID") -> str:
    """Validate a lowercase identifier safe for filenames, CLI args, and RPC fields."""
    if not isinstance(value, str) or not AGENT_ID_RE.fullmatch(value):
        raise ValueError(f"invalid {label}")
    return value


def get_controller_id() -> str:
    """Return the configured controller identity (`ATLAS_AGENT_ID`)."""
    raw = os.environ.get("ATLAS_AGENT_ID", DEFAULT_CONTROLLER_ID).strip()
    return validate_agent_id(raw, "controller ID")


def get_agents() -> tuple[str, ...]:
    """Return configured unique worker agent IDs (`ATLAS_AGENTS`, comma-separated)."""
    raw = os.environ.get("ATLAS_AGENTS")
    if raw is None or not raw.strip():
        return DEFAULT_AGENTS
    items = [part.strip() for part in raw.split(",") if part.strip()]
    if not items:
        raise ValueError("ATLAS_AGENTS must contain at least one agent ID")
    validated = [validate_agent_id(item, "worker agent ID") for item in items]
    if len(set(validated)) != len(validated):
        raise ValueError("ATLAS_AGENTS must not contain duplicate agent IDs")
    return tuple(validated)


def get_runtime(default: str = DEFAULT_RUNTIME) -> str:
    """Return the outbound event runtime label (`ATLAS_RUNTIME`)."""
    val = os.environ.get("ATLAS_RUNTIME", default).strip()
    if not val or len(val.encode("utf-8")) > 60 or "\x00" in val:
        raise ValueError("invalid ATLAS_RUNTIME")
    return val


def get_queue_dir(default: Path | None = None) -> Path:
    """Return the queue storage directory (`ATLAS_QUEUE_DIR`)."""
    raw = os.environ.get("ATLAS_QUEUE_DIR")
    if raw and raw.strip():
        return Path(raw.strip()).expanduser()
    if default is not None:
        return default
    return Path.cwd() / "queue"


def get_socket_name() -> str:
    """Return the Linux abstract Unix socket name (`ATLAS_SOCKET_NAME`)."""
    name = os.environ.get("ATLAS_SOCKET_NAME", DEFAULT_SOCKET_NAME).strip()
    if not name or "\x00" in name or len(name) > 100:
        raise ValueError("invalid ATLAS_SOCKET_NAME")
    return name


def get_server_user() -> str:
    """Return the expected server Unix account for SO_PEERCRED checks (`ATLAS_SERVER_USER`)."""
    user = os.environ.get("ATLAS_SERVER_USER", "").strip()
    if not user:
        raise ValueError("ATLAS_SERVER_USER must be configured")
    if not re.fullmatch(r"[a-zA-Z_][a-zA-Z0-9_.-]{0,63}", user):
        raise ValueError("invalid ATLAS_SERVER_USER")
    return user


def get_worker_command() -> str:
    """Return the remote forced worker command (`ATLAS_WORKER_COMMAND`)."""
    cmd = os.environ.get("ATLAS_WORKER_COMMAND", DEFAULT_WORKER_COMMAND).strip()
    if not cmd or not cmd.startswith("/") or any(ch.isspace() for ch in cmd):
        raise ValueError("ATLAS_WORKER_COMMAND must be an absolute path without whitespace")
    return cmd


def get_ssh_alias_prefix(override: str | None = None) -> str:
    """Return the SSH alias prefix for the CLI client (`ATLAS_SSH_ALIAS_PREFIX`)."""
    prefix = override
    if prefix is None:
        prefix = os.environ.get("ATLAS_SSH_ALIAS_PREFIX", DEFAULT_SSH_ALIAS_PREFIX)
    if prefix.startswith("-") or not re.fullmatch(r"[a-zA-Z0-9_.-]+", prefix):
        raise ValueError("invalid ATLAS_SSH_ALIAS_PREFIX")
    return prefix


def get_ssh_target() -> str:
    """Return the controller SSH target (`ATLAS_SSH_TARGET`), e.g. `user@host.example`."""
    target = os.environ.get("ATLAS_SSH_TARGET", "").strip()
    if not target or target.startswith("-") or not re.fullmatch(r"[a-zA-Z0-9._@-]+", target):
        raise ValueError("ATLAS_SSH_TARGET must be configured as a valid user@host or alias")
    return target


def get_ssh_key() -> Path:
    """Return the controller SSH identity file path (`ATLAS_SSH_KEY`)."""
    raw = os.environ.get("ATLAS_SSH_KEY")
    if raw and raw.strip():
        return Path(raw.strip()).expanduser()
    return Path.home() / ".ssh" / "atlas-bridge" / "id_ed25519"


def get_vault_root() -> Path:
    """Return the local reference vault directory (`ATLAS_VAULT`)."""
    raw = os.environ.get("ATLAS_VAULT", "").strip()
    if not raw:
        raise ValueError("ATLAS_VAULT must be configured to read reference context")
    return Path(raw).expanduser()


def get_worker_state_dir(agent: str) -> Path:
    """Return the worker adapter private state directory (`ATLAS_WORKER_STATE_DIR`)."""
    validate_agent_id(agent, "worker agent ID")
    raw = os.environ.get("ATLAS_WORKER_STATE_DIR")
    base = (
        Path(raw.strip()).expanduser()
        if raw and raw.strip()
        else Path.home() / ".local" / "state" / "atlas-bridge"
    )
    return base / agent


def get_peek_interval(agent: str) -> int:
    """Return minimum peek interval seconds for an agent."""
    raw_default = os.environ.get("ATLAS_PEEK_INTERVAL", str(DEFAULT_PEEK_INTERVAL)).strip()
    try:
        default_val = int(raw_default)
    except ValueError as exc:
        raise ValueError("ATLAS_PEEK_INTERVAL must be an integer") from exc
    if default_val < 0 or default_val > 3600:
        raise ValueError("ATLAS_PEEK_INTERVAL must be between 0 and 3600 seconds")

    overrides = os.environ.get("ATLAS_PEEK_INTERVALS", "").strip()
    if overrides:
        for item in overrides.split(","):
            item = item.strip()
            if not item:
                continue
            if ":" not in item:
                raise ValueError("ATLAS_PEEK_INTERVALS entries must use agent:seconds format")
            name, sec = item.split(":", 1)
            if name.strip() == agent:
                try:
                    parsed = int(sec.strip())
                except ValueError as exc:
                    raise ValueError("ATLAS_PEEK_INTERVALS value must be an integer") from exc
                if parsed < 0 or parsed > 3600:
                    raise ValueError("ATLAS_PEEK_INTERVALS value must be between 0 and 3600")
                return parsed
    return default_val


def get_blocked_as_failed_agents() -> frozenset[str]:
    """Return agents whose completion writer maps 'blocked' to 'failed' with a label suffix."""
    raw = os.environ.get("ATLAS_OUTBOX_BLOCKED_AS_FAILED_AGENTS", "").strip()
    if not raw:
        return frozenset()
    return frozenset(
        validate_agent_id(part.strip(), "worker agent ID")
        for part in raw.split(",")
        if part.strip()
    )
