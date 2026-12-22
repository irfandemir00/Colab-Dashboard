# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Unit and edge-case tests for the colab_bridge JSON-RPC dispatcher."""

from __future__ import annotations

import json
import os

from colab_bridge.dispatcher import BridgeDispatcher
from colab_bridge.protocol import JSONRPC_VERSION, PROTOCOL_VERSION, RpcErrorCode


def test_ready_notification_shape() -> None:
    """Verify startup notification conforms to the Rust SidecarEvent contract."""
    dispatcher = BridgeDispatcher()
    notif = dispatcher.ready_notification()
    assert notif["jsonrpc"] == JSONRPC_VERSION
    assert notif["method"] == "bridge.event"
    assert "id" not in notif
    assert notif["params"]["event"] == "ready"
    assert notif["params"]["data"]["pid"] == os.getpid()
    assert notif["params"]["data"]["protocol_version"] == PROTOCOL_VERSION


def test_ping_echoes_nonce_and_metadata() -> None:
    """Verify bridge.ping echoes client nonce and returns valid metadata."""
    dispatcher = BridgeDispatcher()
    line = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "bridge.ping",
            "params": {"nonce": "nonce-check"},
        }
    )
    resp = dispatcher.handle_line(line)
    assert resp is not None
    assert resp["id"] == 1
    assert resp["result"]["status"] == "pong"
    assert resp["result"]["nonce"] == "nonce-check"
    assert resp["result"]["pid"] == os.getpid()


def test_ping_rejects_non_string_nonce() -> None:
    """Verify bridge.ping returns INVALID_PARAMS when nonce is not a string."""
    dispatcher = BridgeDispatcher()
    line = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "bridge.ping",
            "params": {"nonce": 12345},
        }
    )
    resp = dispatcher.handle_line(line)
    assert resp is not None
    assert resp["error"]["code"] == int(RpcErrorCode.INVALID_PARAMS)


def test_diagnostics_returns_required_fields() -> None:
    """Verify bridge.diagnostics returns all fields expected by DiagnosticsResult."""
    dispatcher = BridgeDispatcher()
    line = json.dumps({"jsonrpc": "2.0", "id": 3, "method": "bridge.diagnostics"})
    resp = dispatcher.handle_line(line)
    assert resp is not None
    result = resp["result"]
    assert isinstance(result["python_version"], str) and result["python_version"]
    assert isinstance(result["python_executable"], str) and result["python_executable"]
    assert isinstance(result["colab_cli_available"], bool)
    assert isinstance(result["ssh_available"], bool)
    assert isinstance(result["platform"], str) and result["platform"]


def test_shutdown_toggles_exit_flag() -> None:
    """Verify bridge.shutdown acknowledges and requests clean loop termination."""
    dispatcher = BridgeDispatcher()
    assert not dispatcher.should_exit
    line = json.dumps({"jsonrpc": "2.0", "id": 4, "method": "bridge.shutdown"})
    resp = dispatcher.handle_line(line)
    assert resp is not None
    assert resp["result"] == {"status": "shutting_down"}
    assert dispatcher.should_exit


def test_invalid_frames_and_unknown_methods() -> None:
    """Verify malformed frames produce structured JSON-RPC error responses."""
    dispatcher = BridgeDispatcher()
    assert dispatcher.handle_line("   \n") is None

    bad_json = dispatcher.handle_line("{broken")
    assert bad_json is not None
    assert bad_json["error"]["code"] == int(RpcErrorCode.PARSE_ERROR)

    bad_id = dispatcher.handle_line(
        json.dumps({"jsonrpc": "2.0", "id": -5, "method": "bridge.ping"})
    )
    assert bad_id is not None
    assert bad_id["error"]["code"] == int(RpcErrorCode.INVALID_REQUEST)

    bool_id = dispatcher.handle_line(
        json.dumps({"jsonrpc": "2.0", "id": True, "method": "bridge.ping"})
    )
    assert bool_id is not None
    assert bool_id["error"]["code"] == int(RpcErrorCode.INVALID_REQUEST)

    bad_ver = dispatcher.handle_line(
        json.dumps({"jsonrpc": "1.0", "id": 9, "method": "bridge.ping"})
    )
    assert bad_ver is not None
    assert bad_ver["error"]["code"] == int(RpcErrorCode.INVALID_REQUEST)

    bad_params = dispatcher.handle_line(
        json.dumps({"jsonrpc": "2.0", "id": 10, "method": "bridge.ping", "params": [1, 2]})
    )
    assert bad_params is not None
    assert bad_params["error"]["code"] == int(RpcErrorCode.INVALID_PARAMS)

    unknown = dispatcher.handle_line(
        json.dumps({"jsonrpc": "2.0", "id": 11, "method": "nonexistent.call"})
    )
    assert unknown is not None
    assert unknown["error"]["code"] == int(RpcErrorCode.METHOD_NOT_FOUND)
