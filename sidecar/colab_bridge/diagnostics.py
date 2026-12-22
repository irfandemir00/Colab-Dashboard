# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Runtime environment diagnostics for the Python sidecar.

Inspects the active interpreter, ``google-colab-cli`` package availability,
and local SSH client presence without performing network I/O.
"""

from __future__ import annotations

import importlib
import importlib.metadata
import platform
import shutil
import sys
from typing import Any


def collect_diagnostics() -> dict[str, Any]:
    """Collect local runtime and dependency diagnostics for the desktop UI.

    Performs read-only local checks (no network requests or VM allocations) so
    the desktop shell can surface missing prerequisites immediately on startup.

    Returns:
        Dictionary matching ``colab_protocol::DiagnosticsResult``.
    """
    colab_cli_version: str | None = None
    colab_cli_available = False

    try:
        colab_cli_version = importlib.metadata.version("google-colab-cli")
    except importlib.metadata.PackageNotFoundError:
        colab_cli_version = None

    try:
        importlib.import_module("colab_cli")
        colab_cli_available = True
    except ImportError:
        colab_cli_available = False

    return {
        "python_version": platform.python_version(),
        "python_executable": sys.executable,
        "colab_cli_version": colab_cli_version,
        "colab_cli_available": colab_cli_available,
        "ssh_available": shutil.which("ssh") is not None,
        "platform": platform.platform(),
    }
