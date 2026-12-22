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
from urllib3.util import connection

from colab_bridge.auth_store import OAUTH_ORIGIN, AuthStore, _refresh_credentials
from colab_bridge.protocol import RpcErrorCode, RpcHandlerError
from colab_bridge.session_service import SessionService
from colab_bridge.transport import GoogleHTTPSAdapter

HOST = "colab.research.google.com"
ASSIGN = f"https://{HOST}/tun/m/assign"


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
