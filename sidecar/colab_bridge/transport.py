# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Connection recovery for Colab, its Jupyter runtimes and Google OAuth."""

from __future__ import annotations

import socket
import ssl
from typing import Any
from urllib.parse import urlsplit

import requests
from requests.adapters import HTTPAdapter
from urllib3.connection import HTTPSConnection
from urllib3.connectionpool import HTTPSConnectionPool

from colab_bridge.protocol import RpcErrorCode, RpcHandlerError


class _GoogleConnection(HTTPSConnection):
    _retry_address: str | None = None

    def connect(self) -> None:
        # Retry only the handshake, before any HTTP request (including an
        # allocation POST) can be sent. Never retry certificate failures.
        try:
            super().connect()
            return
        except ssl.SSLError as exc:
            if not isinstance(exc, ssl.SSLEOFError) and getattr(exc, "reason", None) not in {
                "INVALID_SESSION_ID",
                "UNEXPECTED_EOF_WHILE_READING",
            }:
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


class _KernelRequests:
    """Route Jupyter's module-level HTTP calls without sharing account cookies."""

    def __getattr__(self, name: str) -> Any:
        original = getattr(requests, name)
        if name not in {"get", "post", "delete"}:
            return original

        def send(url: str, **kwargs: Any) -> requests.Response:
            target = urlsplit(url)
            if target.scheme != "https" or not (target.hostname or "").endswith(".r.colab.dev"):
                return original(url, **kwargs)

            with requests.Session() as session:
                session.mount(f"https://{target.netloc}/", GoogleHTTPSAdapter())
                try:
                    return session.request(name, url, **kwargs)
                except requests.exceptions.SSLError as exc:
                    raise RpcHandlerError(
                        RpcErrorCode.DEPENDENCY_UNAVAILABLE,
                        "Secure connection to the Colab kernel failed. "
                        "Check your network or proxy and reconnect.",
                        data={"kind": "kernel_tls_error"},
                    ) from exc

        return send


def create_runtime(*args: Any, **kwargs: Any) -> Any:
    """Configure Jupyter before it loads a saved kernel or creates a new one."""
    from colab_cli.runtime import ColabRuntime
    from jupyter_kernel_client import manager

    # jupyter-kernel-client 0.9 fetch() has no session injection point. Limit
    # the shim to its manager module, leaving requests itself untouched.
    if manager.requests is requests:
        manager.requests = _KernelRequests()
    return ColabRuntime(*args, **kwargs)
