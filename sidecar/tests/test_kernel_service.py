# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Unit tests for the persistent Python kernel pool and streaming execution."""

from __future__ import annotations

import json
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from unittest.mock import MagicMock

import pytest

from colab_bridge.auth_store import AuthStore
from colab_bridge.dispatcher import BridgeDispatcher
from colab_bridge.kernel_service import KernelService
from colab_bridge.protocol import RpcHandlerError


class _FakeKernelClient:
    """Minimal mock of ``jupyter_kernel_client.KernelClient``."""

    def __init__(self) -> None:
        self.interrupt_calls = 0
        self._manager = SimpleNamespace(
            client=SimpleNamespace(
                channels_running=True,
                kernel_socket=SimpleNamespace(sock=SimpleNamespace(connected=True)),
            )
        )

    def interrupt(self) -> None:
        self.interrupt_calls += 1


class _FakeRuntime:
    """In-memory mock of ``ColabRuntime`` supporting streaming IOPub frames."""

    def __init__(
        self,
        *,
        url: str,
        token: str,
        session_name: str | None = None,
        kernel_id: str | None = None,
        session_id: str | None = None,
        on_kernel_started: Any = None,
        on_session_started: Any = None,
    ) -> None:
        self.url = url
        self.token = token
        self.session_name = session_name
        self.kernel_id = kernel_id or "kern-test-01"
        self.session_id = session_id or "sess-test-01"
        self.kernel_client = _FakeKernelClient()
        self.stopped = False
        self.shutdown_kernel_flag = False
        self.executed_codes: list[str] = []
        if on_kernel_started:
            on_kernel_started(self.kernel_id)
        if on_session_started:
            on_session_started(self.session_id)

    def _execute_streaming(
        self,
        code: str,
        output_hook: Any,
        _timeout: float | None,
    ) -> dict[str, Any]:
        self.executed_codes.append(code)
        if "raise" in code:
            output_hook(
                {
                    "header": {"msg_type": "error"},
                    "content": {
                        "ename": "ZeroDivisionError",
                        "evalue": "division by zero",
                        "traceback": ["\x1b[31mZeroDivisionError\x1b[0m: division by zero"],
                    },
                }
            )
            return {
                "content": {
                    "status": "error",
                    "execution_count": len(self.executed_codes),
                    "ename": "ZeroDivisionError",
                    "evalue": "division by zero",
                }
            }

        output_hook(
            {
                "header": {"msg_type": "stream"},
                "content": {"name": "stdout", "text": "hello world\n"},
            }
        )
        output_hook(
            {
                "header": {"msg_type": "stream"},
                "content": {
                    "name": "stderr",
                    "text": "50%|#####     | 50/100\r100%|##########| 100/100",
                },
            }
        )
        output_hook(
            {
                "header": {"msg_type": "display_data"},
                "content": {
                    "data": {"image/png": "iVBORw0KGgo=", "text/plain": "<Figure>"},
                    "metadata": {},
                },
            }
        )
        output_hook(
            {
                "header": {"msg_type": "execute_result"},
                "content": {
                    "execution_count": len(self.executed_codes),
                    "data": {"text/plain": "42"},
                    "metadata": {},
                },
            }
        )
        return {"content": {"status": "ok", "execution_count": len(self.executed_codes)}}

    def stop(self, shutdown_kernel: bool = False) -> None:
        self.stopped = True
        self.shutdown_kernel_flag = shutdown_kernel


class _FakeSessionState:
    def __init__(self) -> None:
        self.name = "train-t4"
        self.url = "https://runtime.local"
        self.token = "tok-1"
        self.endpoint = "m-s-xyz"
        self.kernel_id: str | None = None
        self.session_id: str | None = None


class _FakeStateStore:
    def __init__(self, state: _FakeSessionState) -> None:
        self._state = state

    def get(self, name: str) -> _FakeSessionState | None:
        return self._state if name == self._state.name else None

    def add(self, state: _FakeSessionState) -> None:
        self._state = state


def _make_service(tmp_path: Path) -> tuple[KernelService, list[dict[str, Any]], list[_FakeRuntime]]:
    events: list[dict[str, Any]] = []
    created_runtimes: list[_FakeRuntime] = []

    def _factory(**kwargs: Any) -> _FakeRuntime:
        rt = _FakeRuntime(**kwargs)
        created_runtimes.append(rt)
        return rt

    auth = AuthStore(state_dir=tmp_path)
    fake_state = _FakeSessionState()
    svc = KernelService(
        auth_store=auth,
        event_emitter=events.append,
        runtime_factory=_factory,
        state_store_factory=lambda _account_id: _FakeStateStore(fake_state),
    )
    return svc, events, created_runtimes


def test_persistent_pool_reuses_runtime_and_streams_events(tmp_path: Path) -> None:
    svc, events, created = _make_service(tmp_path)

    attached = svc.attach("acct-1", "train-t4")
    assert attached["kernel_id"] == "kern-test-01"
    assert attached["status"] == "idle"
    assert len(created) == 1

    res1 = svc.execute(
        account_id="acct-1",
        session="train-t4",
        stream_id="s-1",
        cell_id="c-1",
        code="print('hello')",
    )
    assert res1["status"] == "ok"
    assert res1["execution_count"] == 1
    assert len(created) == 1

    # Second execution reuses the exact same pooled runtime without reconnecting.
    res2 = svc.execute(
        account_id="acct-1",
        session="train-t4",
        stream_id="s-2",
        cell_id="c-2",
        code="1 / 0 # raise",
    )
    assert res2["status"] == "error"
    assert res2["error_name"] == "ZeroDivisionError"
    assert len(created) == 1

    output_kinds = [
        ev["params"]["data"]["kind"] for ev in events if ev["params"]["event"] == "kernel_output"
    ]
    assert output_kinds == ["stdout", "stderr", "display_data", "execute_result", "error"]


def _run_cell(svc: KernelService) -> dict[str, Any]:
    return svc.execute(
        account_id="acct-1", session="train-t4", stream_id="s", cell_id="c", code="train()"
    )


def test_closed_socket_replaced_before_submission(tmp_path: Path) -> None:
    svc, _, created = _make_service(tmp_path)
    svc.attach("acct-1", "train-t4")
    old = created[0]
    old.kernel_client._manager.client.kernel_socket.sock = None
    assert _run_cell(svc)["status"] == "ok"
    assert old.stopped and not old.shutdown_kernel_flag
    assert old.executed_codes == []
    assert created[1].kernel_id == old.kernel_id
    assert created[1].executed_codes == ["train()"]


def test_unready_startup_and_silent_probe(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    svc, events, created = _make_service(tmp_path)
    factory = svc._runtime_factory

    def delayed(**kwargs: Any) -> _FakeRuntime:
        rt = factory(**kwargs)
        rt.kernel_client._manager.client.channels_running = len(created) == 3
        return rt

    monkeypatch.setattr(svc, "_runtime_factory", delayed)
    assert svc.execute_silent_if_idle("acct-1", "train-t4", "probe") is None
    assert events == []
    assert _run_cell(svc)["status"] == "ok"
    assert [rt.executed_codes for rt in created] == [[], [], ["train()"]]
    assert created[0].stopped and created[1].stopped


def test_disconnect_after_send_never_replays_cell(tmp_path: Path) -> None:
    svc, _, created = _make_service(tmp_path)
    svc.attach("acct-1", "train-t4")
    rt = created[0]

    def drop(code: str, *_: Any) -> None:
        rt.executed_codes.append(code)
        rt.kernel_client._manager.client.channels_running = False
        raise RuntimeError("Connection was lost.")

    rt._execute_streaming = drop
    with pytest.raises(RpcHandlerError, match="may have run"):
        _run_cell(svc)
    assert len(created) == 1 and rt.executed_codes == ["train()"]
    assert rt.stopped and not rt.shutdown_kernel_flag


def test_expired_proxy_token_refreshed_for_same_endpoint(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    svc, _, created = _make_service(tmp_path)
    state = svc._state_store_for("acct-1").get("train-t4")
    state.token_expires_at = datetime.now(UTC) - timedelta(minutes=1)
    api = MagicMock()
    info = MagicMock(token="fresh", url="https://updated.example")
    info.expires_at.return_value = datetime.now(UTC) + timedelta(hours=1)
    api.list_assignments.return_value = [
        SimpleNamespace(endpoint=state.endpoint, runtime_proxy_info=info)
    ]
    monkeypatch.setattr(svc._auth_store, "create_colab_client", lambda _: api)
    svc.attach("acct-1", "train-t4")
    assert created[0].token == state.token == "fresh"
    assert created[0].url == info.url


def test_interrupt_and_detach_preserve_remote_vm(tmp_path: Path) -> None:
    svc, _events, created = _make_service(tmp_path)
    svc.attach("acct-1", "train-t4")

    interrupted = svc.interrupt("acct-1", "train-t4")
    assert interrupted["interrupted"] is True
    assert created[0].kernel_client.interrupt_calls == 1
    assert created[0].stopped is False

    detached = svc.detach("acct-1", "train-t4")
    assert detached["detached"] is True
    assert created[0].stopped is True
    assert created[0].shutdown_kernel_flag is False


def test_dispatcher_routes_kernel_rpcs(tmp_path: Path) -> None:
    svc, _events, _created = _make_service(tmp_path)
    dispatcher = BridgeDispatcher(auth_store=AuthStore(state_dir=tmp_path), kernel_service=svc)

    req = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": 9,
            "method": "kernel.attach",
            "params": {"account_id": "acct-1", "session": "train-t4"},
        }
    )
    resp = dispatcher.handle_line(req)
    assert resp is not None
    assert resp["result"]["kernel_id"] == "kern-test-01"
    assert sys.version_info >= (3, 11)
