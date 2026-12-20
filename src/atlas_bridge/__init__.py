"""Atlas Bridge: restricted-transport message bridge for isolated worker agents."""

from atlas_bridge.protocol import (
    AGENTS,
    ATLAS,
    MAX_TURNS,
    PROTOCOL_VERSION,
    make,
    receive,
    validate,
)

__version__ = "1.1.0.dev0"

__all__ = [
    "AGENTS",
    "ATLAS",
    "MAX_TURNS",
    "PROTOCOL_VERSION",
    "__version__",
    "make",
    "receive",
    "validate",
]
