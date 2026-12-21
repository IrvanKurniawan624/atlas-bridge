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

__version__ = "0.2.0b2"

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
