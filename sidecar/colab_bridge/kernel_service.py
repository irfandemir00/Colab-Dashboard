# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Persistent in-memory Colab Jupyter kernel pool with live output streaming
and non-destructive cell interruption.
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any

from colab_bridge.auth_store import AuthStore
from colab_bridge.kernel_events import iopub_message_to_event, normalize_output_to_event
from colab_bridge.protocol import RpcErrorCode, RpcHandlerError, make_notification

logger = logging.getLogger(__name__)

EventEmitter = Callable[[dict[str, Any]], None]
RuntimeFactory = Callable[..., Any]
StateStoreFactory = Callable[[str], Any]


def _default_runtime_factory(**kwargs: Any) -> Any:
    """Construct a live ``colab_cli.runtime.ColabRuntime`` instance."""
    from colab_cli.runtime import ColabRuntime

    return ColabRuntime(**kwargs)


@dataclass
class _PooledKernel:
    """In-memory handle for a persistent remote Jupyter WebSocket runtime."""

    account_id: str
    session: str
    endpoint: str
    runtime: Any
    exec_lock: threading.Lock = field(default_factory=threading.Lock)
    execution_counter: int = 0


class KernelService:
    """Manages persistent ``ColabRuntime`` instances and real-time cell execution."""

    def __init__(
        self,
        auth_store: AuthStore,
        event_emitter: EventEmitter | None = None,
        runtime_factory: RuntimeFactory | None = None,
        state_store_factory: StateStoreFactory | None = None,
    ) -> None:
        """Initialize the kernel pool bound to an [`AuthStore`] and event sink."""
        self._auth_store = auth_store
        self._event_emitter: EventEmitter = event_emitter or (lambda _frame: None)
        self._runtime_factory: RuntimeFactory = runtime_factory or _default_runtime_factory
        self._state_store_factory: StateStoreFactory | None = state_store_factory
        self._pool_lock = threading.Lock()
        self._pool: dict[tuple[str, str], _PooledKernel] = {}

    def set_event_emitter(self, emitter: EventEmitter) -> None:
        """Replace the asynchronous notification emitter used for live streaming."""
        self._event_emitter = emitter

    def _emit_event(self, event_name: str, data: dict[str, Any]) -> None:
        """Emit a typed ``bridge.event`` JSON-RPC notification to stdout."""
        frame = make_notification(
            "bridge.event",
            {
                "event": event_name,
                "data": data,
            },
        )
        try:
            self._event_emitter(frame)
        except Exception as exc:
            logger.warning("Failed to emit sidecar event '%s': %s", event_name, exc)

    def _emit_status(self, account_id: str, session: str, state: str) -> None:
        """Push a ``kernel_status`` lifecycle notification."""
        self._emit_event(
            "kernel_status",
            {
                "account_id": account_id,
                "session": session,
                "state": state,
            },
        )

    def _state_store_for(self, account_id: str) -> Any:
        """Open the profile-isolated ``colab_cli.state.StateStore``."""
        if self._state_store_factory is not None:
            return self._state_store_factory(account_id)
        from colab_cli.state import StateStore

        return StateStore(path=str(self._auth_store.session_store_path(account_id)))

    def _resolve_session_connection(self, account_id: str, session: str) -> tuple[Any, str]:
        """Resolve local or remote assignment info and build a ``ColabRuntime``."""
        store = self._state_store_for(account_id)
        local = store.get(session)
        if local is not None:

            def _on_kernel_started(kid: str) -> None:
                local.kernel_id = kid
                store.add(local)

            def _on_session_started(sid: str) -> None:
                local.session_id = sid
                store.add(local)

            runtime = self._runtime_factory(
                url=local.url,
                token=local.token,
                session_name=local.name,
                kernel_id=local.kernel_id,
                session_id=local.session_id,
                on_kernel_started=_on_kernel_started,
                on_session_started=_on_session_started,
            )
            return runtime, local.endpoint

        client = self._auth_store.create_colab_client(account_id)
        matched = next((a for a in client.list_assignments() if a.endpoint == session), None)
        if matched is None:
            raise RpcHandlerError(
                RpcErrorCode.NOT_FOUND,
                f"Session '{session}' not found on account '{account_id}'",
            )
        runtime = self._runtime_factory(
            url=matched.runtime_proxy_info.url,
            token=matched.runtime_proxy_info.token,
            session_name=session,
        )
        return runtime, matched.endpoint

    def _get_or_create_pooled(self, account_id: str, session: str) -> _PooledKernel:
        """Return an existing pooled kernel or attach a fresh ``ColabRuntime``."""
        key = (account_id, session)
        with self._pool_lock:
            existing = self._pool.get(key)
            if existing is not None:
                return existing

        self._emit_status(account_id, session, "starting")
        runtime, endpoint = self._resolve_session_connection(account_id, session)

        # Touch ``kernel_client`` eagerly so the WebSocket channel is warm before execution.
        try:
            _ = runtime.kernel_client
        except Exception as exc:
            self._emit_status(account_id, session, "disconnected")
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Failed to connect to Colab kernel for '{session}': {exc}",
            ) from exc

        pooled = _PooledKernel(
            account_id=account_id,
            session=session,
            endpoint=endpoint,
            runtime=runtime,
        )
        with self._pool_lock:
            current = self._pool.get(key)
            if current is not None:
                try:
                    runtime.stop(shutdown_kernel=False)
                except Exception:
                    logger.debug("Duplicate runtime close ignored during race")
                return current
            self._pool[key] = pooled

        self._emit_status(account_id, session, "idle")
        return pooled

    def attach(self, account_id: str, session: str) -> dict[str, Any]:
        """Attach to or reuse a persistent remote Jupyter kernel connection."""
        pooled = self._get_or_create_pooled(account_id, session)
        return {
            "account_id": account_id,
            "session": session,
            "kernel_id": getattr(pooled.runtime, "kernel_id", None),
            "status": "idle",
        }

    def execute(
        self,
        *,
        account_id: str,
        session: str,
        stream_id: str,
        cell_id: str,
        code: str,
        timeout_secs: float | None = None,
    ) -> dict[str, Any]:
        """Execute ``code`` on the pooled kernel while streaming outputs live."""
        pooled = self._get_or_create_pooled(account_id, session)
        started = time.monotonic()

        with pooled.exec_lock:
            self._emit_status(account_id, session, "busy")
            last_error_name: str | None = None
            last_error_value: str | None = None
            reported_exec_count: int | None = None
            reply_status = "ok"

            try:
                if hasattr(pooled.runtime, "_execute_streaming"):

                    def _raw_hook(msg: dict[str, Any]) -> None:
                        nonlocal last_error_name, last_error_value, reported_exec_count
                        ev = iopub_message_to_event(
                            stream_id=stream_id,
                            cell_id=cell_id,
                            account_id=account_id,
                            session=session,
                            message=msg,
                        )
                        if ev is None:
                            return
                        if ev["kind"] == "execute_result" and ev.get("execution_count") is not None:
                            reported_exec_count = int(ev["execution_count"])
                        if ev["kind"] == "error":
                            last_error_name = ev.get("ename")
                            last_error_value = ev.get("evalue")
                        self._emit_event("kernel_output", ev)

                    reply = pooled.runtime._execute_streaming(code, _raw_hook, timeout_secs)
                    content = reply.get("content", {}) if isinstance(reply, dict) else {}
                    reply_status = str(content.get("status", "ok"))
                    if content.get("execution_count") is not None:
                        reported_exec_count = int(content["execution_count"])
                    if reply_status == "error" and last_error_name is None:
                        last_error_name = str(content.get("ename", "Error"))
                        last_error_value = str(content.get("evalue", "Execution failed"))
                        tb = content.get("traceback", [])
                        self._emit_event(
                            "kernel_output",
                            {
                                "stream_id": stream_id,
                                "cell_id": cell_id,
                                "account_id": account_id,
                                "session": session,
                                "kind": "error",
                                "ename": last_error_name,
                                "evalue": last_error_value,
                                "traceback": [str(line) for line in tb]
                                if isinstance(tb, list)
                                else [],
                            },
                        )
                else:

                    def _formatted_hook(out: dict[str, Any]) -> None:
                        nonlocal last_error_name, last_error_value, reported_exec_count
                        ev = normalize_output_to_event(
                            stream_id=stream_id,
                            cell_id=cell_id,
                            account_id=account_id,
                            session=session,
                            output=out,
                        )
                        if ev is None:
                            return
                        if ev["kind"] == "execute_result" and ev.get("execution_count") is not None:
                            reported_exec_count = int(ev["execution_count"])
                        if ev["kind"] == "error":
                            last_error_name = ev.get("ename")
                            last_error_value = ev.get("evalue")
                        self._emit_event("kernel_output", ev)

                    outputs = pooled.runtime.execute_code(
                        code,
                        allow_stdin=False,
                        output_hook=_formatted_hook,
                        timeout=timeout_secs,
                    )
                    for out in outputs:
                        if out.get("output_type") == "error":
                            reply_status = "error"
                            if last_error_name is None:
                                last_error_name = str(out.get("ename", "Error"))
                                last_error_value = str(out.get("evalue", ""))
                                self._emit_event(
                                    "kernel_output",
                                    {
                                        "stream_id": stream_id,
                                        "cell_id": cell_id,
                                        "account_id": account_id,
                                        "session": session,
                                        "kind": "error",
                                        "ename": last_error_name,
                                        "evalue": last_error_value,
                                        "traceback": [
                                            str(line) for line in out.get("traceback", [])
                                        ],
                                    },
                                )
            except TimeoutError as exc:
                self._emit_status(account_id, session, "idle")
                raise RpcHandlerError(RpcErrorCode.OPERATION_TIMEOUT, str(exc)) from exc
            except Exception as exc:
                self.detach(account_id, session)
                raise RpcHandlerError(
                    RpcErrorCode.INTERNAL_ERROR,
                    f"Kernel execution failed: {exc}",
                ) from exc
            finally:
                with self._pool_lock:
                    still_pooled = (account_id, session) in self._pool
                if still_pooled:
                    self._emit_status(account_id, session, "idle")

            if reported_exec_count is None:
                pooled.execution_counter += 1
                reported_exec_count = pooled.execution_counter
            else:
                pooled.execution_counter = max(pooled.execution_counter, reported_exec_count)

            normalized_status = (
                reply_status if reply_status in ("ok", "error", "abort") else "error"
            )
            duration_ms = int((time.monotonic() - started) * 1000)
            result: dict[str, Any] = {
                "stream_id": stream_id,
                "cell_id": cell_id,
                "status": normalized_status,
                "execution_count": reported_exec_count,
                "duration_ms": duration_ms,
            }
            if last_error_name is not None:
                result["error_name"] = last_error_name
            if last_error_value is not None:
                result["error_value"] = last_error_value
            return result

    def interrupt(self, account_id: str, session: str) -> dict[str, Any]:
        """Interrupt a running cell via SIGINT without stopping the remote VM."""
        key = (account_id, session)
        with self._pool_lock:
            pooled = self._pool.get(key)

        if pooled is None:
            # Attempt direct interrupt via freshly resolved kernel handle.
            pooled = self._get_or_create_pooled(account_id, session)

        try:
            kc = pooled.runtime.kernel_client
            if hasattr(kc, "interrupt"):
                kc.interrupt()
            elif hasattr(kc, "_manager") and hasattr(kc._manager, "interrupt_kernel"):
                kc._manager.interrupt_kernel()
            else:
                raise RuntimeError("Kernel client does not expose an interrupt method")
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Failed to interrupt kernel for '{session}': {exc}",
            ) from exc

        return {
            "account_id": account_id,
            "session": session,
            "interrupted": True,
        }

    def detach(self, account_id: str, session: str) -> dict[str, Any]:
        """Close the local WebSocket channel while leaving the remote VM running."""
        key = (account_id, session)
        with self._pool_lock:
            pooled = self._pool.pop(key, None)

        if pooled is not None:
            try:
                pooled.runtime.stop(shutdown_kernel=False)
            except Exception as exc:
                logger.debug("Ignored error detaching runtime '%s': %s", session, exc)
            self._emit_status(account_id, session, "disconnected")
            return {"account_id": account_id, "session": session, "detached": True}

        return {"account_id": account_id, "session": session, "detached": False}

    def is_busy(self, account_id: str, session: str) -> bool:
        """Return ``True`` when a pooled kernel is currently executing a cell."""
        key = (account_id, session)
        with self._pool_lock:
            pooled = self._pool.get(key)
        if pooled is None:
            return False
        return pooled.exec_lock.locked()

    def execute_silent_if_idle(
        self,
        account_id: str,
        session: str,
        code: str,
        timeout_secs: float = 5.0,
    ) -> str | None:
        """Execute a lightweight probe on the kernel ONLY if it is currently idle.

        Uses ``exec_lock.acquire(blocking=False)`` so an actively training GPU
        cell is never delayed or blocked. Returns collected ``stdout`` text on
        success, or ``None`` when the kernel is busy or execution fails.
        """
        key = (account_id, session)
        with self._pool_lock:
            pooled = self._pool.get(key)
        if pooled is None:
            try:
                pooled = self._get_or_create_pooled(account_id, session)
            except Exception as exc:
                logger.debug("Telemetry kernel attach skipped for '%s': %s", session, exc)
                return None

        if not pooled.exec_lock.acquire(blocking=False):
            return None

        stdout_chunks: list[str] = []
        try:
            if hasattr(pooled.runtime, "_execute_streaming"):

                def _silent_raw_hook(msg: dict[str, Any]) -> None:
                    if msg.get("msg_type") == "stream":
                        content = msg.get("content", {})
                        if content.get("name") == "stdout":
                            stdout_chunks.append(str(content.get("text", "")))

                pooled.runtime._execute_streaming(code, _silent_raw_hook, timeout_secs)
            else:

                def _silent_formatted_hook(out: dict[str, Any]) -> None:
                    if out.get("output_type") == "stream" and out.get("name") == "stdout":
                        stdout_chunks.append(str(out.get("text", "")))

                outputs = pooled.runtime.execute_code(
                    code,
                    allow_stdin=False,
                    output_hook=_silent_formatted_hook,
                    timeout=timeout_secs,
                )
                if not stdout_chunks:
                    for out in outputs:
                        if out.get("output_type") == "stream" and out.get("name") == "stdout":
                            stdout_chunks.append(str(out.get("text", "")))
        except Exception as exc:
            logger.debug("Silent idle telemetry probe failed for '%s': %s", session, exc)
            return None
        finally:
            pooled.exec_lock.release()

        return "".join(stdout_chunks)

    def close_all(self) -> None:
        """Detach all pooled local WebSocket channels cleanly during sidecar shutdown."""
        with self._pool_lock:
            entries = list(self._pool.values())
            self._pool.clear()
        for pooled in entries:
            try:
                pooled.runtime.stop(shutdown_kernel=False)
            except Exception as exc:
                logger.debug("Ignored error closing pooled runtime '%s': %s", pooled.session, exc)
