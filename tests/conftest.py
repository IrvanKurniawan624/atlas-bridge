"""Discard inherited bridge configuration before importing any test modules."""

import os

for key in tuple(os.environ):
    if key.startswith("ATLAS_") or key == "SSH_ORIGINAL_COMMAND":
        del os.environ[key]
