# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Exercise Colab's HTTPS transport without credentials or network access."""

import io
import socket
import ssl
from pathlib import Path
from unittest.mock import MagicMock

import pytest
import requests
from jupyter_kernel_client import manager
from urllib3.util import connection

from colab_bridge.auth_store import OAUTH_ORIGIN, AuthStore, _refresh_credentials
from colab_bridge.kernel_service import _default_runtime_factory
from colab_bridge.protocol import RpcErrorCode, RpcHandlerError
from colab_bridge.session_service import SessionService
from colab_bridge.transport import GoogleHTTPSAdapter

HOST = "colab.research.google.com"
ASSIGN = f"https://{HOST}/tun/m/assign"
RUNTIME = "https://8080-gpu-test.us-west4.prod.r.colab.dev"


def _invalid_session() -> ssl.SSLError:
    error = ssl.SSLError(1, "invalid session id")
    error.reason = "INVALID_SESSION_ID"
    return error


@pytest.mark.parametrize("failure", [_invalid_session(), ConnectionResetError()])
def test_handshake_recovery_sends_one_post(
    failure: OSError, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    store = AuthStore(state_dir=tmp_path)
    ipv6 = MagicMock(family=socket.AF_INET6)
    ipv4 = MagicMock(family=socket.AF_INET)
    dial = MagicMock(side_effect=[ipv6, ipv4])
    monkeypatch.setattr(connection, "create_connection", dial)
    address = (socket.AF_INET, socket.SOCK_STREAM, 6, "", ("192.0.2.1", 443))
    monkeypatch.setattr(socket, "getaddrinfo", MagicMock(return_value=[address]))
    tls = MagicMock()
    tls.makefile.return_value = io.BytesIO(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
    handshake = MagicMock(side_effect=[failure, tls])
    monkeypatch.setattr(ssl.SSLContext, "wrap_socket", handshake)

    with requests.Session() as session:
        session.trust_env = False
        monkeypatch.setattr(store, "get_authorized_session", lambda _: session)
        client = store.create_colab_client("test")
        assert client.session.post(ASSIGN, data=b"{}").status_code == 200
        assert not isinstance(session.get_adapter("https://example.org/"), GoogleHTTPSAdapter)

    ipv6.close.assert_called_once()
    assert [call.args[0][0] for call in dial.call_args_list] == [HOST, "192.0.2.1"]
    assert [call.kwargs["server_hostname"] for call in handshake.call_args_list] == [HOST, HOST]
    sent = b"".join(call.args[0] for call in tls.sendall.call_args_list)
    assert sent.count(b"POST /tun/m/assign ") == 1
    assert f"Host: {HOST}\r\n".encode() in sent


@pytest.mark.parametrize(
    ("failure", "attempts"), [(ssl.SSLCertVerificationError(), 1), (_invalid_session(), 2)]
)
def test_tls_failure_is_bounded_and_reported(
    failure: ssl.SSLError, attempts: int, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    store = AuthStore(state_dir=tmp_path)
    monkeypatch.setattr(store, "get_profile", lambda _: {"id": "test"})
    dial = MagicMock(return_value=MagicMock(family=socket.AF_INET))
    monkeypatch.setattr(connection, "create_connection", dial)
    monkeypatch.setattr(ssl.SSLContext, "wrap_socket", MagicMock(side_effect=failure))
    with requests.Session() as session:
        session.trust_env = False
        monkeypatch.setattr(store, "get_authorized_session", lambda _: session)
        with pytest.raises(RpcHandlerError) as error:
            SessionService(store).create_session("test", "T4")

    assert dial.call_count == attempts
    assert error.value.code == RpcErrorCode.DEPENDENCY_UNAVAILABLE
    assert error.value.data == {"kind": "tls_error", "accelerator": "T4"}
    assert "nbh=" not in error.value.message


def test_refresh_uses_google_transport() -> None:
    creds = MagicMock()
    _refresh_credentials(creds)
    request = creds.refresh.call_args.args[0]
    assert isinstance(request.session.get_adapter(OAUTH_ORIGIN + "token"), GoogleHTTPSAdapter)


@pytest.fixture
def kernel_manager(monkeypatch: pytest.MonkeyPatch) -> manager.KernelHttpManager:
    monkeypatch.setenv("NO_PROXY", "*")
    monkeypatch.setattr(manager, "requests", requests)
    runtime = _default_runtime_factory(url=RUNTIME, token="test-token")
    return manager.KernelHttpManager(
        server_url=runtime.url,
        token=runtime.token,
        headers={"X-Colab-Runtime-Proxy-Token": runtime.token},
    )


def test_kernel_tls_eof_before_post_recovers(
    kernel_manager: manager.KernelHttpManager, monkeypatch: pytest.MonkeyPatch
) -> None:
    ipv6 = MagicMock(family=socket.AF_INET6)
    dial = MagicMock(side_effect=[ipv6, MagicMock(family=socket.AF_INET)])
    monkeypatch.setattr(connection, "create_connection", dial)
    address = (socket.AF_INET, socket.SOCK_STREAM, 6, "", ("192.0.2.2", 443))
    monkeypatch.setattr(socket, "getaddrinfo", MagicMock(return_value=[address]))
    tls = MagicMock()
    tls.makefile.return_value = io.BytesIO(
        b'HTTP/1.1 201 Created\r\nConnection: close\r\n\r\n{"id":"kernel-1"}'
    )
    handshake = MagicMock(side_effect=[ssl.SSLEOFError(), tls])
    monkeypatch.setattr(ssl.SSLContext, "wrap_socket", handshake)

    assert kernel_manager.start_kernel("python3")["id"] == "kernel-1"
    host = RUNTIME.removeprefix("https://")
    assert [call.args[0][0] for call in dial.call_args_list] == [host, "192.0.2.2"]
    assert [call.kwargs["server_hostname"] for call in handshake.call_args_list] == [host, host]
    sent = b"".join(call.args[0] for call in tls.sendall.call_args_list)
    assert sent.count(b"POST /api/kernels ") == 1
    assert b"X-Colab-Runtime-Proxy-Token: test-token" in sent
    assert b"Authorization: Bearer test-token" in sent


@pytest.mark.parametrize("after_send", [False, True])
def test_kernel_tls_failure_does_not_replay_post(
    kernel_manager: manager.KernelHttpManager,
    monkeypatch: pytest.MonkeyPatch,
    after_send: bool,
) -> None:
    dial = MagicMock(return_value=MagicMock(family=socket.AF_INET))
    monkeypatch.setattr(connection, "create_connection", dial)
    tls = MagicMock()
    tls.makefile.return_value.readline.side_effect = ssl.SSLEOFError()
    handshake = MagicMock(return_value=tls)
    if not after_send:
        handshake.side_effect = ssl.SSLCertVerificationError()
    monkeypatch.setattr(ssl.SSLContext, "wrap_socket", handshake)
    with pytest.raises(RpcHandlerError) as error:
        kernel_manager.start_kernel("python3")
    assert error.value.data == {"kind": "kernel_tls_error"}
    assert dial.call_count == 1
    assert tls.sendall.called == after_send
