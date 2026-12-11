"""Shared runtime directory resolution for legacy Python tools."""

from __future__ import annotations

import os
from pathlib import Path


def resolve_legacy_dirs() -> tuple[Path, Path, Path]:
    """Return the data, certificate, and cache directories for legacy tools.

    Environment variables take precedence over the repository-local runtime
    defaults. The data directory is created on demand; certificate and cache
    directories are created by the tools that need them.
    """
    repo_root = Path(__file__).resolve().parent.parent
    configured_data_dir = os.environ.get("SW_TOOLKIT_DATA_DIR")
    data_dir = (
        Path(configured_data_dir).expanduser().resolve()
        if configured_data_dir
        else repo_root / "runtime" / "data"
    )
    certs_dir = Path(
        os.environ.get("SW_TOOLKIT_CERTS_DIR") or repo_root / "runtime" / "certs"
    ).expanduser().resolve()
    cache_dir = Path(
        os.environ.get("SW_TOOLKIT_CACHE_DIR") or repo_root / "runtime" / "cache"
    ).expanduser().resolve()
    data_dir.mkdir(parents=True, exist_ok=True)
    return data_dir, certs_dir, cache_dir
