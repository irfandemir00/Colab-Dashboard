# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Unit and edge-case tests for isolated multi-account auth and session services."""

from __future__ import annotations

import json
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any
from unittest.mock import MagicMock

import pytest
from colab_cli.client import (
    Accelerator,
    AssignmentVariant,
    ColabRequestError,
    ListedAssignment,
    PostAssignmentResponse,
    RuntimeProxyInfo,
    Shape,
    TooManyAssignmentsError,
)
from colab_cli.consumption import ConsumptionUserInfo

from colab_bridge.auth_store import (
    DEFAULT_CLI_KEYRING_SERVICE,
    DEFAULT_CLI_KEYRING_USERNAME,
    KEYRING_USERNAME,
    AuthStore,
)
from colab_bridge.dispatcher import BridgeDispatcher
from colab_bridge.protocol import RpcErrorCode
from colab_bridge.session_service import SessionService, build_colab_web_url


class MemoryKeyring:
    """In-memory KeyringAdapter isolating tests from the host OS credential vault."""

    def __init__(self) -> None:
        self._secrets: dict[tuple[str, str], str] = {}

    def get_password(self, service_name: str, username: str) -> str | None:
        return self._secrets.get((service_name, username))

    def set_password(self, service_name: str, username: str, password: str) -> None:
        self._secrets[(service_name, username)] = password

    def delete_password(self, service_name: str, username: str) -> None:
        self._secrets.pop((service_name, username), None)


@dataclass
class _FakeResponse:
    status_code: int
    reason: str = "Bad Request"


def _make_proxy_info(url: str = "https://runtime.colab.example") -> RuntimeProxyInfo:
    return RuntimeProxyInfo(token="tok-123", tokenExpiresInSeconds=3600, url=url)


def test_import_default_cli_and_isolated_removal(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """Verify default CLI credentials and sessions import into isolated profile storage."""
    keyring = MemoryKeyring()
    token_payload = json.dumps({"token": "ya29.fake", "refresh_token": "1//fake"})
    keyring.set_password(DEFAULT_CLI_KEYRING_SERVICE, DEFAULT_CLI_KEYRING_USERNAME, token_payload)

    default_cli_dir = tmp_path / "cli"
    default_cli_dir.mkdir()
    (default_cli_dir / "sessions.json").write_text(
        json.dumps(
            {
                "s1": {
                    "name": "s1",
                    "token": "tok-123",
                    "url": "https://runtime.colab.example",
                    "endpoint": "m-s-111",
                    "variant": "GPU",
                    "accelerator": "T4",
                    "machine_shape": "STANDARD",
                }
            }
        ),
        encoding="utf-8",
    )

    store = AuthStore(
        state_dir=tmp_path / "dashboard",
        keyring_adapter=keyring,
        default_cli_dir=default_cli_dir,
    )
    monkeypatch.setattr(store, "_resolve_email_from_token_json", lambda _t: "alice@example.com")

    listed = store.list_accounts()
    assert listed["default_cli_available"] is True
    assert listed["accounts"] == []

    profile = store.import_default_cli(label="Personal")
    pid = profile["id"]
    assert profile["label"] == "Personal"
    assert profile["email"] == "alice@example.com"
    assert profile["imported_from_default_cli"] is True
    assert keyring.get_password(f"colab-dashboard:{pid}", KEYRING_USERNAME) == token_payload
    assert store.session_store_path(pid).is_file()

    renamed = store.update_label(pid, "Work")
    assert renamed["label"] == "Work"

    removed = store.remove_account(pid)
    assert removed == {"account_id": pid, "removed_credential": True}
    assert keyring.get_password(f"colab-dashboard:{pid}", KEYRING_USERNAME) is None
    assert not store.session_store_path(pid).is_file()
    # Default CLI token must remain untouched.
    assert (
        keyring.get_password(DEFAULT_CLI_KEYRING_SERVICE, DEFAULT_CLI_KEYRING_USERNAME)
        == token_payload
    )


def test_multi_account_usage_aggregates_partial_failures(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """Verify one failing account does not block usage telemetry for healthy accounts."""
    keyring = MemoryKeyring()
    store = AuthStore(state_dir=tmp_path / "dashboard", keyring_adapter=keyring)
    store._save_profiles(
        [
            {
                "id": "acc-1",
                "label": "Personal",
                "email": "p@example.com",
                "auth_method": "oauth2",
                "imported_from_default_cli": False,
                "created_at": "2026-12-22T00:00:00Z",
            },
            {
                "id": "acc-2",
                "label": "Work",
                "email": "w@example.com",
                "auth_method": "oauth2",
                "imported_from_default_cli": False,
                "created_at": "2026-12-22T00:00:00Z",
            },
        ]
    )

    healthy_client = MagicMock()
    healthy_client.get_consumption_user_info.return_value = ConsumptionUserInfo(
        paidComputeUnitsBalance=84.5,
        consumptionRateHourly=1.96,
        assignmentsCount=1,
    )

    def _fake_client(account_id: str) -> Any:
        if account_id == "acc-1":
            return healthy_client
        raise RuntimeError("token expired")

    monkeypatch.setattr(store, "create_colab_client", _fake_client)

    usage = store.fetch_usage()
    assert len(usage["usages"]) == 1
    assert usage["usages"][0]["account_id"] == "acc-1"
    assert usage["usages"][0]["paid_compute_units_balance"] == pytest.approx(84.5)
    assert len(usage["errors"]) == 1
    assert usage["errors"][0]["account_id"] == "acc-2"


def test_session_lifecycle_and_quota_error_mapping(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """Verify session create, list, quota classification, web URL, and stop via dispatcher."""
    keyring = MemoryKeyring()
    store = AuthStore(state_dir=tmp_path / "dashboard", keyring_adapter=keyring)
    store._save_profiles(
        [
            {
                "id": "acc-1",
                "label": "Personal",
                "email": "alice@example.com",
                "auth_method": "oauth2",
                "imported_from_default_cli": False,
                "created_at": "2026-12-22T00:00:00Z",
            }
        ]
    )

    fake_client = MagicMock()
    fake_client.assign.return_value = PostAssignmentResponse(
        accelerator=Accelerator.T4,
        endpoint="m-s-gpu-01",
        runtimeProxyInfo=_make_proxy_info(),
        variant=AssignmentVariant.GPU,
    )
    fake_client.list_assignments.return_value = [
        ListedAssignment(
            accelerator=Accelerator.T4,
            endpoint="m-s-gpu-01",
            variant=AssignmentVariant.GPU,
            machineShape=Shape.HIGH_RAM,
            runtimeProxyInfo=_make_proxy_info(),
        )
    ]

    monkeypatch.setattr(store, "create_colab_client", lambda _aid: fake_client)

    service = SessionService(store)
    dispatcher = BridgeDispatcher(auth_store=store, session_service=service)

    create_resp = dispatcher.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "sessions.create",
                "params": {
                    "account_id": "acc-1",
                    "name": "train-01",
                    "accelerator": "T4",
                    "high_mem": True,
                },
            }
        )
    )
    assert create_resp is not None
    created = create_resp["result"]["session"]
    assert created["name"] == "train-01"
    assert created["endpoint"] == "m-s-gpu-01"
    assert created["accelerator"] == "T4"
    assert created["machine_shape"] == "high_ram"

    list_resp = dispatcher.handle_line(
        json.dumps({"jsonrpc": "2.0", "id": 2, "method": "sessions.list"})
    )
    assert list_resp is not None
    listed = list_resp["result"]["sessions"]
    assert len(listed) == 1
    assert listed[0]["name"] == "train-01"
    assert listed[0]["status"] == "idle"

    url_resp = dispatcher.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 3,
                "method": "sessions.web_url",
                "params": {"account_id": "acc-1", "session": "train-01"},
            }
        )
    )
    assert url_resp is not None
    assert url_resp["result"]["url"] == build_colab_web_url("m-s-gpu-01")
    assert "m-s-gpu-01" in url_resp["result"]["url"]

    # TooManyAssignmentsError -> QUOTA_EXCEEDED + kind=too_many_assignments
    fake_client.assign.side_effect = TooManyAssignmentsError("412 precondition failed")
    quota_resp = dispatcher.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 4,
                "method": "sessions.create",
                "params": {"account_id": "acc-1", "accelerator": "A100"},
            }
        )
    )
    assert quota_resp is not None
    assert quota_resp["error"]["code"] == int(RpcErrorCode.QUOTA_EXCEEDED)
    assert quota_resp["error"]["data"]["kind"] == "too_many_assignments"

    # HTTP 400 -> QUOTA_EXCEEDED + kind=accelerator_quota
    fake_client.assign.side_effect = ColabRequestError(
        "bad request",
        request=None,
        response=_FakeResponse(400),
    )
    bad_acc_resp = dispatcher.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 5,
                "method": "sessions.create",
                "params": {"account_id": "acc-1", "accelerator": "H100"},
            }
        )
    )
    assert bad_acc_resp is not None
    assert bad_acc_resp["error"]["code"] == int(RpcErrorCode.QUOTA_EXCEEDED)
    assert bad_acc_resp["error"]["data"]["kind"] == "accelerator_quota"

    # Stop session cleans up backend and local store.
    stop_resp = dispatcher.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 6,
                "method": "sessions.stop",
                "params": {"account_id": "acc-1", "session": "train-01"},
            }
        )
    )
    assert stop_resp is not None
    assert stop_resp["result"]["endpoint"] == "m-s-gpu-01"
    fake_client.unassign.assert_called_once_with("m-s-gpu-01")
    assert datetime.now(UTC) + timedelta(seconds=1) > datetime.now(UTC)
