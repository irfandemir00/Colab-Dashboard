# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Entrypoint for running ``python -m colab_bridge`` as a stdio NDJSON sidecar.

Configures UTF-8 stdio encoding, directs all structured logs strictly to
``stderr``, emits the startup ``ready`` notification, and dispatches NDJSON
requests concurrently on a worker pool so long-running ``kernel.execute`` calls
stream outputs while ``kernel.interrupt`` and health checks remain responsive.
"""

from __future__ import annotations

import json
import logging
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from typing import Any

from colab_bridge.dispatcher import BridgeDispatcher

_STDOUT_LOCK = threading.Lock()


def _configure_stdio() -> None:
    """Ensure ``stdin`` and ``stdout`` use UTF-8 regardless of Windows locale."""
    if hasattr(sys.stdin, "reconfigure"):
        sys.stdin.reconfigure(encoding="utf-8")
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", line_buffering=True)
    if hasattr(sys.stderr, "reconfigure"):
        sys.stderr.reconfigure(encoding="utf-8", line_buffering=True)


def _write_frame(frame: dict[str, Any]) -> None:
    """Serialize a single JSON-RPC frame atomically as compact NDJSON to ``stdout``."""
    encoded = json.dumps(frame, ensure_ascii=False, separators=(",", ":"))
    with _STDOUT_LOCK:
        sys.stdout.write(encoded + "\n")
        sys.stdout.flush()


def _is_shutdown_request(raw_line: str) -> bool:
    """Check whether a raw NDJSON line requests ``bridge.shutdown``."""
    try:
        parsed = json.loads(raw_line)
    except json.JSONDecodeError:
        return False
    return isinstance(parsed, dict) and parsed.get("method") == "bridge.shutdown"


def main() -> int:
    """Run the concurrent NDJSON request-response loop until shutdown or EOF.

    Returns:
        Process exit status code (``0`` on clean termination).
    """
    _configure_stdio()
    logging.basicConfig(
        stream=sys.stderr,
        level=logging.INFO,
        format="%(asctime)s [%(levelname)s] %(name)s: %(message)s",
    )
    logger = logging.getLogger("colab_bridge")

    dispatcher = BridgeDispatcher(event_emitter=_write_frame)
    _write_frame(dispatcher.ready_notification())
    logger.info("colab_bridge sidecar ready")

    def _process_line(line: str) -> None:
        response = dispatcher.handle_line(line)
        if response is not None:
            _write_frame(response)

    with ThreadPoolExecutor(max_workers=8, thread_name_prefix="colab-rpc") as executor:
        try:
            for raw_line in sys.stdin:
                if not raw_line.strip():
                    continue
                if _is_shutdown_request(raw_line):
                    _process_line(raw_line)
                    logger.info("Received bridge.shutdown; exiting cleanly")
                    break
                executor.submit(_process_line, raw_line)
        except KeyboardInterrupt:
            logger.info("Interrupted; exiting cleanly")
        finally:
            dispatcher._telemetry_service.close_all()
            dispatcher._kernel_service.close_all()

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
