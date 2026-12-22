# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""JSON-RPC 2.0 wire protocol constants and envelope builders for colab_bridge.

All messages exchanged over ``stdin`` and ``stdout`` are single-line UTF-8
encoded JSON objects (NDJSON). Diagnostic logging must never be emitted to
``stdout`` to preserve framing integrity.
"""

from __future__ import annotations

import enum
from typing import Any

JSONRPC_VERSION: str = "2.0"
PROTOCOL_VERSION: str = "0.1.0"


class RpcErrorCode(enum.IntEnum):
    """Standard JSON-RPC 2.0 and sidecar-specific numeric error codes.

    Values mirror ``crates/colab-protocol/src/error.rs`` so the Rust client
    can dispatch structured recovery flows without parsing error strings.
    """

    PARSE_ERROR = -32700
    INVALID_REQUEST = -32600
    METHOD_NOT_FOUND = -32601
    INVALID_PARAMS = -32602
    INTERNAL_ERROR = -32603
    DEPENDENCY_UNAVAILABLE = -32001
    OPERATION_TIMEOUT = -32002
    AUTH_REQUIRED = -32003
    QUOTA_EXCEEDED = -32004
    NOT_FOUND = -32005


class RpcHandlerError(Exception):
    """Structured exception raised by RPC method handlers.

    Caught by the dispatcher and converted directly into a JSON-RPC 2.0 error
    response without crashing the sidecar event loop.
    """

    def __init__(
        self,
        code: RpcErrorCode,
        message: str,
        data: dict[str, Any] | None = None,
    ) -> None:
        """Initialize the handler error with a typed code and diagnostic text.

        Args:
            code: Machine-readable JSON-RPC error code.
            message: Concise English diagnostic explanation.
            data: Optional structured context dictionary.
        """
        super().__init__(message)
        self.code = code
        self.message = message
        self.data = data


def make_result_response(request_id: int, result: Any) -> dict[str, Any]:
    """Build a compliant JSON-RPC 2.0 success response dictionary.

    Args:
        request_id: Non-negative integer request identifier echoed from client.
        result: JSON-serializable return payload.

    Returns:
        Dictionary ready for compact single-line JSON serialization.
    """
    return {
        "jsonrpc": JSONRPC_VERSION,
        "id": request_id,
        "result": result,
    }


def make_error_response(
    request_id: int | None,
    code: RpcErrorCode,
    message: str,
    data: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Build a compliant JSON-RPC 2.0 error response dictionary.

    Args:
        request_id: Correlated request identifier, or ``None`` if parsing failed.
        code: Machine-readable error classification code.
        message: English technical description of the failure.
        data: Optional structured diagnostic metadata.

    Returns:
        Dictionary representing a JSON-RPC 2.0 error envelope.
    """
    error_obj: dict[str, Any] = {
        "code": int(code),
        "message": message,
    }
    if data is not None:
        error_obj["data"] = data
    return {
        "jsonrpc": JSONRPC_VERSION,
        "id": request_id if request_id is not None else 0,
        "error": error_obj,
    }


def make_notification(method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
    """Build an unsolicited JSON-RPC 2.0 server-to-client notification.

    Args:
        method: Dot-namespaced notification channel (e.g. ``"bridge.event"``).
        params: Optional structured payload dictionary.

    Returns:
        Dictionary without an ``id`` field per JSON-RPC 2.0 notification rules.
    """
    payload: dict[str, Any] = {
        "jsonrpc": JSONRPC_VERSION,
        "method": method,
    }
    if params is not None:
        payload["params"] = params
    return payload
