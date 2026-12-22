# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Multi-account Google Colab session listing, allocation, kernel restart,
and termination services built on ``colab_cli``.
"""

from __future__ import annotations

import logging
import uuid
from typing import Any
from urllib.parse import quote

from colab_bridge.auth_store import AuthStore
from colab_bridge.protocol import RpcErrorCode, RpcHandlerError

logger = logging.getLogger(__name__)

COLAB_WEB_HOST = "https://colab.research.google.com"

_GPU_ACCELERATORS = frozenset({"T4", "L4", "G4", "A100", "H100"})
_TPU_ACCELERATORS = frozenset({"V5E1", "V6E1"})
_HIGH_MEM_ONLY = frozenset({"L4", "V5E1", "V6E1"})


def _normalize_accelerator_wire(raw: str) -> str:
    """Map Colab wire accelerator strings (``NONE``, ``T4``, ...) to protocol enum names."""
    upper = raw.upper()
    if upper in ("NONE", "CPU", ""):
        return "CPU"
    return upper


def _normalize_shape_wire(raw: Any) -> str:
    """Normalize ``colab_cli.client.Shape`` values to ``standard`` or ``high_ram``."""
    name = getattr(raw, "name", str(raw)).upper()
    if "HIGH" in name or str(raw) == "1":
        return "high_ram"
    return "standard"


def build_colab_web_url(endpoint: str, host: str = COLAB_WEB_HOST) -> str:
    """Build a direct Colab Web UI reconnect URL for an existing backend endpoint."""
    host_clean = host.rstrip("/")
    backend_path = f"/tun/m/{endpoint}"
    dbu_value = quote(backend_path, safe="")
    fragment_value = f"{host_clean}{backend_path}"
    return f"{host_clean}/notebooks/empty.ipynb?dbu={dbu_value}#datalabBackendUrl={fragment_value}"


class SessionService:
    """Coordinates Colab VM assignments across all isolated account profiles."""

    def __init__(self, auth_store: AuthStore) -> None:
        """Bind the session service to an [`AuthStore`] instance."""
        self._auth_store = auth_store

    def _state_store_for(self, account_id: str) -> Any:
        """Open the profile-isolated ``colab_cli.state.StateStore``."""
        from colab_cli.state import StateStore

        return StateStore(path=str(self._auth_store.session_store_path(account_id)))

    def list_sessions(self, account_id: str | None = None) -> dict[str, Any]:
        """List active Colab assignments across one or all registered profiles."""
        if account_id is not None:
            profiles = [self._auth_store.get_profile(account_id)]
        else:
            profiles = self._auth_store.list_accounts()["accounts"]

        sessions: list[dict[str, Any]] = []
        errors: list[dict[str, str]] = []

        for profile in profiles:
            pid = str(profile["id"])
            try:
                account_sessions = self._list_sessions_for_profile(profile)
                sessions.extend(account_sessions)
            except Exception as exc:
                errors.append({"account_id": pid, "message": str(exc)})

        return {"sessions": sessions, "errors": errors}

    def _list_sessions_for_profile(self, profile: dict[str, Any]) -> list[dict[str, Any]]:
        """Query Google assignments and reconcile with the profile's local session store."""
        pid = str(profile["id"])
        client = self._auth_store.create_colab_client(pid)
        store = self._state_store_for(pid)

        assignments = client.list_assignments()
        local_sessions = store.list()
        active_endpoints = {a.endpoint for a in assignments}

        # Prune stale local records whose backend VM is no longer active.
        for local_name, local_state in list(local_sessions.items()):
            if local_state.endpoint not in active_endpoints:
                store.remove(local_name)
                local_sessions.pop(local_name, None)

        local_by_endpoint = {s.endpoint: s for s in local_sessions.values()}
        results: list[dict[str, Any]] = []

        for assignment in assignments:
            local = local_by_endpoint.get(assignment.endpoint)
            if local is not None:
                status = "busy" if local.running else "idle"
                running_task = local.running
                name = local.name
                kernel_id = local.kernel_id
            else:
                status = "orphaned"
                running_task = None
                name = assignment.endpoint[:12]
                kernel_id = None

            variant_name = getattr(assignment.variant, "name", str(assignment.variant))
            results.append(
                {
                    "account_id": pid,
                    "account_label": str(profile.get("label", pid)),
                    "account_email": profile.get("email"),
                    "name": name,
                    "endpoint": assignment.endpoint,
                    "accelerator": _normalize_accelerator_wire(assignment.accelerator.value),
                    "variant": variant_name,
                    "machine_shape": _normalize_shape_wire(assignment.machine_shape),
                    "status": status,
                    "running_task": running_task,
                    "runtime_url": assignment.runtime_proxy_info.url,
                    "kernel_id": kernel_id,
                }
            )
        return results

    def create_session(
        self,
        account_id: str,
        accelerator: str,
        name: str | None = None,
        high_mem: bool = False,
    ) -> dict[str, Any]:
        """Allocate a new Colab VM on the specified account profile."""
        import requests
        from colab_cli.client import (
            Accelerator,
            ColabRequestError,
            PostAssignmentResponse,
            TooManyAssignmentsError,
            Variant,
            resolve_assign_shape,
        )
        from colab_cli.state import SessionState
        from colab_cli.utils import get_status_code

        profile = self._auth_store.get_profile(account_id)
        acc_upper = accelerator.upper()
        if acc_upper == "CPU":
            variant = Variant.DEFAULT
            cli_accelerator = Accelerator.NONE
        elif acc_upper in _GPU_ACCELERATORS:
            variant = Variant.GPU
            cli_accelerator = Accelerator(acc_upper)
        elif acc_upper in _TPU_ACCELERATORS:
            variant = Variant.TPU
            cli_accelerator = Accelerator(acc_upper)
        else:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                f"Unsupported accelerator '{accelerator}'",
            )

        notice: str | None = None
        if high_mem and acc_upper in _HIGH_MEM_ONLY:
            notice = (
                f"{acc_upper} only offers a single high-memory machine shape; "
                "explicit high_mem flag was normalized."
            )

        shape = resolve_assign_shape(cli_accelerator, high_mem=high_mem)
        session_name = (name or "").strip() or f"{acc_upper.lower()}-{uuid.uuid4().hex[:6]}"
        client = self._auth_store.create_colab_client(account_id)

        try:
            res = client.assign(
                uuid.uuid4(),
                variant=variant,
                accelerator=cli_accelerator,
                shape=shape,
            )
        except TooManyAssignmentsError as exc:
            raise RpcHandlerError(
                RpcErrorCode.QUOTA_EXCEEDED,
                "Too many active Colab sessions or temporary capacity limit reached. "
                "Stop an existing session or try another accelerator.",
                data={
                    "kind": "too_many_assignments",
                    "http_status": 412,
                    "accelerator": acc_upper,
                },
            ) from exc
        except requests.exceptions.ReadTimeout as exc:
            raise RpcHandlerError(
                RpcErrorCode.OPERATION_TIMEOUT,
                f"Allocation request for {acc_upper} timed out. Refresh sessions to verify.",
            ) from exc
        except requests.exceptions.SSLError as exc:
            raise RpcHandlerError(
                RpcErrorCode.DEPENDENCY_UNAVAILABLE,
                "Could not establish a secure connection to Colab. "
                "Check your network or proxy settings and try again.",
                data={"kind": "tls_error", "accelerator": acc_upper},
            ) from exc
        except requests.exceptions.ConnectionError as exc:
            raise RpcHandlerError(
                RpcErrorCode.DEPENDENCY_UNAVAILABLE,
                "Connection to Colab failed. Refresh sessions before trying again.",
                data={"kind": "connection_error", "accelerator": acc_upper},
            ) from exc
        except ColabRequestError as exc:
            status = get_status_code(exc)
            if status == 400:
                raise RpcHandlerError(
                    RpcErrorCode.QUOTA_EXCEEDED,
                    f"Backend rejected accelerator '{acc_upper}'. This account may lack "
                    "quota or entitlement for the requested hardware.",
                    data={
                        "kind": "accelerator_quota",
                        "http_status": 400,
                        "accelerator": acc_upper,
                    },
                ) from exc
            if status in (401, 403):
                raise RpcHandlerError(
                    RpcErrorCode.AUTH_REQUIRED,
                    f"Authentication rejected (HTTP {status}). Re-authenticate this account.",
                    data={
                        "kind": "auth_expired",
                        "http_status": status,
                        "accelerator": acc_upper,
                    },
                ) from exc
            if status in (502, 503, 504):
                raise RpcHandlerError(
                    RpcErrorCode.QUOTA_EXCEEDED,
                    f"Colab backend returned HTTP {status} for {acc_upper}. Capacity may be "
                    "temporarily unavailable or Colab Terms of Service need browser acceptance.",
                    data={
                        "kind": "capacity_unavailable",
                        "http_status": status,
                        "accelerator": acc_upper,
                    },
                ) from exc
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Colab allocation failed: {exc}",
            ) from exc

        if isinstance(res, PostAssignmentResponse):
            token = res.runtime_proxy_info.token
            url = res.runtime_proxy_info.url
            endpoint = res.endpoint
            expires_at = res.runtime_proxy_info.expires_at()
        else:
            token = res.runtime_proxy_info.token
            url = res.runtime_proxy_info.url
            endpoint = res.endpoint
            expires_at = res.runtime_proxy_info.expires_at()

        store = self._state_store_for(account_id)
        local_state = SessionState(
            name=session_name,
            token=token,
            url=url,
            endpoint=endpoint,
            token_expires_at=expires_at,
            variant=variant.value,
            accelerator=cli_accelerator.value,
            machine_shape=shape.name,
        )
        store.add(local_state)

        effective_shape = (
            "high_ram" if (shape.name == "HIGH_RAM" or acc_upper in _HIGH_MEM_ONLY) else "standard"
        )
        return {
            "session": {
                "account_id": account_id,
                "account_label": str(profile.get("label", account_id)),
                "account_email": profile.get("email"),
                "name": session_name,
                "endpoint": endpoint,
                "accelerator": acc_upper,
                "variant": variant.value,
                "machine_shape": effective_shape,
                "status": "idle",
                "running_task": None,
                "runtime_url": url,
                "kernel_id": None,
            },
            "notice": notice,
        }

    def stop_session(self, account_id: str, session: str) -> dict[str, Any]:
        """Shut down the kernel and unassign a single Colab VM."""
        from colab_bridge.transport import create_runtime

        client = self._auth_store.create_colab_client(account_id)
        store = self._state_store_for(account_id)
        local = store.get(session)

        if local is not None:
            try:
                create_runtime(
                    local.url,
                    local.token,
                    kernel_id=local.kernel_id,
                ).stop(shutdown_kernel=True)
            except Exception as exc:
                logger.debug("Kernel shutdown skipped during stop_session: %s", exc)
            client.unassign(local.endpoint)
            store.remove(session)
            return {
                "account_id": account_id,
                "session": session,
                "endpoint": local.endpoint,
            }

        assignments = client.list_assignments()
        matched = next((a for a in assignments if a.endpoint == session), None)
        if matched is None:
            raise RpcHandlerError(
                RpcErrorCode.NOT_FOUND,
                f"Session '{session}' not found on account '{account_id}'",
            )

        client.unassign(matched.endpoint)
        for local_name, local_state in list(store.list().items()):
            if local_state.endpoint == matched.endpoint:
                store.remove(local_name)

        return {
            "account_id": account_id,
            "session": session,
            "endpoint": matched.endpoint,
        }

    def stop_all_sessions(self, account_id: str | None = None) -> dict[str, Any]:
        """Terminate all active Colab sessions for one or all accounts."""
        if account_id is not None:
            profiles = [self._auth_store.get_profile(account_id)]
        else:
            profiles = self._auth_store.list_accounts()["accounts"]

        stopped_count = 0
        errors: list[dict[str, str]] = []

        for profile in profiles:
            pid = str(profile["id"])
            try:
                listed = self._list_sessions_for_profile(profile)
                for item in listed:
                    target = item["name"] if item["status"] != "orphaned" else item["endpoint"]
                    self.stop_session(pid, target)
                    stopped_count += 1
            except Exception as exc:
                errors.append({"account_id": pid, "message": str(exc)})

        return {
            "stopped_count": stopped_count,
            "errors": errors,
        }

    def restart_kernel(self, account_id: str, session: str) -> dict[str, Any]:
        """Restart the Jupyter kernel of a tracked or remote Colab session."""
        from colab_bridge.transport import create_runtime

        store = self._state_store_for(account_id)
        local = store.get(session)

        if local is None:
            client = self._auth_store.create_colab_client(account_id)
            matched = next((a for a in client.list_assignments() if a.endpoint == session), None)
            if matched is None:
                raise RpcHandlerError(
                    RpcErrorCode.NOT_FOUND,
                    f"Session '{session}' not found on account '{account_id}'",
                )
            runtime = create_runtime(
                matched.runtime_proxy_info.url,
                matched.runtime_proxy_info.token,
            )
            try:
                runtime.restart()
            finally:
                runtime.stop()
            return {
                "account_id": account_id,
                "session": session,
                "kernel_id": runtime.kernel_id,
            }

        def _on_kernel_started(kid: str) -> None:
            local.kernel_id = kid
            store.add(local)

        def _on_session_started(sid: str) -> None:
            local.session_id = sid
            store.add(local)

        runtime = create_runtime(
            local.url,
            local.token,
            kernel_id=local.kernel_id,
            session_id=local.session_id,
            on_kernel_started=_on_kernel_started,
            on_session_started=_on_session_started,
        )
        try:
            runtime.restart()
        finally:
            runtime.stop()

        return {
            "account_id": account_id,
            "session": session,
            "kernel_id": local.kernel_id,
        }

    def web_url(self, account_id: str, session: str) -> dict[str, Any]:
        """Return a Colab Web UI URL attaching directly to an existing VM."""
        store = self._state_store_for(account_id)
        local = store.get(session)
        if local is not None:
            return {"url": build_colab_web_url(local.endpoint)}

        client = self._auth_store.create_colab_client(account_id)
        matched = next((a for a in client.list_assignments() if a.endpoint == session), None)
        if matched is None:
            raise RpcHandlerError(
                RpcErrorCode.NOT_FOUND,
                f"Session '{session}' not found on account '{account_id}'",
            )
        return {"url": build_colab_web_url(matched.endpoint)}
