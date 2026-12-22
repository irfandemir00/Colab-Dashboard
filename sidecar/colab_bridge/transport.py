# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Connection recovery for direct HTTPS requests to Colab and Google OAuth."""

from __future__ import annotations

import socket
import ssl
from typing import Any

from requests.adapters import HTTPAdapter
from urllib3.connection import HTTPSConnection
from urllib3.connectionpool import HTTPSConnectionPool


class _GoogleConnection(HTTPSConnection):
    _retry_address: str | None = None

    def connect(self) -> None:
        # Retry only the handshake, before any HTTP request (including an
        # allocation POST) can be sent. Never retry certificate failures.
        try:
            super().connect()
            return
        except ssl.SSLError as exc:
            if getattr(exc, "reason", None) != "INVALID_SESSION_ID":
                raise
        except ConnectionResetError:
            pass

        use_ipv4 = self.sock is not None and self.sock.family == socket.AF_INET6
        self.close()
        if use_ipv4:
            try:
                addresses = socket.getaddrinfo(
                    self.host, self.port, socket.AF_INET, socket.SOCK_STREAM
                )
                self._retry_address = addresses[0][4][0]
            except socket.gaierror:
                pass  # IPv6-only network. Retry with the normal resolver.
        try:
            super().connect()
        finally:
            self._retry_address = None

    def _new_conn(self) -> socket.socket:
        if self._retry_address is None:
            return super()._new_conn()
        # Override only the TCP destination. Restore the DNS name before
        # urllib3 sends SNI, verifies the certificate or builds the Host header.
        hostname = self.host
        try:
            self.host = self._retry_address
            return super()._new_conn()
        finally:
            self.host = hostname


class _GooglePool(HTTPSConnectionPool):
    ConnectionCls = _GoogleConnection


class GoogleHTTPSAdapter(HTTPAdapter):
    """Keep the fallback local to this adapter and leave proxy handling intact."""

    def init_poolmanager(self, *args: Any, **kwargs: Any) -> None:
        super().init_poolmanager(*args, **kwargs)
        self.poolmanager.pool_classes_by_scheme = {
            **self.poolmanager.pool_classes_by_scheme,
            "https": _GooglePool,
        }
