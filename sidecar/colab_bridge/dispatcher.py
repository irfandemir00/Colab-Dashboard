# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""JSON-RPC 2.0 request dispatcher for the Colab Dashboard Python sidecar."""

from __future__ import annotations

import json
import logging
import os
from collections.abc import Callable
from typing import Any

from colab_bridge.auth_store import AuthStore
from colab_bridge.diagnostics import collect_diagnostics
from colab_bridge.files_service import FilesService
from colab_bridge.kernel_service import EventEmitter, KernelService
from colab_bridge.protocol import (
    JSONRPC_VERSION,
    PROTOCOL_VERSION,
    RpcErrorCode,
    RpcHandlerError,
    make_error_response,
    make_notification,
    make_result_response,
)
from colab_bridge.session_service import SessionService
from colab_bridge.telemetry_service import TelemetryService
from colab_bridge.vm_ops_service import VmOpsService

logger = logging.getLogger(__name__)

MethodHandler = Callable[[dict[str, Any]], Any]


def _require_str(params: dict[str, Any], field: str) -> str:
    """Validate and extract a required non-empty string parameter."""
    value = params.get(field)
    if not isinstance(value, str) or not value.strip():
        raise RpcHandlerError(
            RpcErrorCode.INVALID_PARAMS,
            f"Parameter '{field}' must be a non-empty string",
        )
    return value


def _optional_str(params: dict[str, Any], field: str) -> str | None:
    """Validate and extract an optional string parameter."""
    value = params.get(field)
    if value is None:
        return None
    if not isinstance(value, str):
        raise RpcHandlerError(
            RpcErrorCode.INVALID_PARAMS,
            f"Parameter '{field}' must be a string when provided",
        )
    return value


def _optional_bool(params: dict[str, Any], field: str, default: bool) -> bool:
    """Validate and extract an optional boolean parameter."""
    value = params.get(field)
    if value is None:
        return default
    if not isinstance(value, bool):
        raise RpcHandlerError(
            RpcErrorCode.INVALID_PARAMS,
            f"Parameter '{field}' must be a boolean when provided",
        )
    return value


def _optional_float(params: dict[str, Any], field: str) -> float | None:
    """Validate and extract an optional numeric parameter as float."""
    value = params.get(field)
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise RpcHandlerError(
            RpcErrorCode.INVALID_PARAMS,
            f"Parameter '{field}' must be a number when provided",
        )
    return float(value)


class BridgeDispatcher:
    """Routes validated NDJSON RPC frames to strongly typed sidecar handlers.

    Maintains a ``should_exit`` flag toggled by ``bridge.shutdown`` so the
    main stdio loop terminates gracefully without dropping in-flight replies.
    """

    def __init__(
        self,
        auth_store: AuthStore | None = None,
        session_service: SessionService | None = None,
        kernel_service: KernelService | None = None,
        telemetry_service: TelemetryService | None = None,
        files_service: FilesService | None = None,
        vm_ops_service: VmOpsService | None = None,
        event_emitter: EventEmitter | None = None,
    ) -> None:
        """Initialize the dispatcher and register all RPC methods."""
        self.should_exit: bool = False
        self._auth_store = auth_store or AuthStore()
        self._session_service = session_service or SessionService(self._auth_store)
        self._kernel_service = kernel_service or KernelService(
            self._auth_store,
            event_emitter=event_emitter,
        )
        self._telemetry_service = telemetry_service or TelemetryService(
            self._auth_store,
            self._kernel_service,
            event_emitter=event_emitter,
        )
        self._files_service = files_service or FilesService(
            self._auth_store,
            event_emitter=event_emitter,
        )
        self._vm_ops_service = vm_ops_service or VmOpsService(
            self._auth_store,
            self._session_service,
            self._kernel_service,
            event_emitter=event_emitter,
        )
        self._handlers: dict[str, MethodHandler] = {
            "bridge.ping": self._handle_ping,
            "bridge.diagnostics": self._handle_diagnostics,
            "bridge.shutdown": self._handle_shutdown,
            "accounts.list": self._handle_accounts_list,
            "accounts.import_default_cli": self._handle_accounts_import_default_cli,
            "accounts.start_oauth": self._handle_accounts_start_oauth,
            "accounts.complete_oauth": self._handle_accounts_complete_oauth,
            "accounts.add_adc": self._handle_accounts_add_adc,
            "accounts.update_label": self._handle_accounts_update_label,
            "accounts.remove": self._handle_accounts_remove,
            "accounts.usage": self._handle_accounts_usage,
            "sessions.list": self._handle_sessions_list,
            "sessions.create": self._handle_sessions_create,
            "sessions.stop": self._handle_sessions_stop,
            "sessions.stop_all": self._handle_sessions_stop_all,
            "sessions.restart_kernel": self._handle_sessions_restart_kernel,
            "sessions.web_url": self._handle_sessions_web_url,
            "kernel.attach": self._handle_kernel_attach,
            "kernel.execute": self._handle_kernel_execute,
            "kernel.interrupt": self._handle_kernel_interrupt,
            "kernel.detach": self._handle_kernel_detach,
            "telemetry.subscribe": self._handle_telemetry_subscribe,
            "telemetry.unsubscribe": self._handle_telemetry_unsubscribe,
            "files.list": self._handle_files_list,
            "files.upload": self._handle_files_upload,
            "files.download": self._handle_files_download,
            "files.delete": self._handle_files_delete,
            "files.read_text": self._handle_files_read_text,
            "files.write_text": self._handle_files_write_text,
            "files.mkdir": self._handle_files_mkdir,
            "packages.list": self._handle_packages_list,
            "packages.install": self._handle_packages_install,
            "drive.mount": self._handle_drive_mount,
            "ssh.connection_info": self._handle_ssh_connection_info,
            "ssh.generate_key": self._handle_ssh_generate_key,
            "shell.exec_oneshot": self._handle_shell_exec_oneshot,
        }

    def ready_notification(self) -> dict[str, Any]:
        """Construct the initial readiness notification emitted on startup."""
        return make_notification(
            "bridge.event",
            {
                "event": "ready",
                "data": {
                    "pid": os.getpid(),
                    "protocol_version": PROTOCOL_VERSION,
                },
            },
        )

    def handle_line(self, raw_line: str) -> dict[str, Any] | None:
        """Parse and dispatch a single NDJSON line from ``stdin``.

        Blank lines are ignored and return ``None``. Malformed JSON or invalid
        envelopes yield compliant JSON-RPC 2.0 error responses rather than
        raising uncaught exceptions.
        """
        stripped = raw_line.strip()
        if not stripped:
            return None

        try:
            payload = json.loads(stripped)
        except json.JSONDecodeError as exc:
            logger.warning("Failed to parse JSON frame: %s", exc)
            return make_error_response(None, RpcErrorCode.PARSE_ERROR, f"Invalid JSON: {exc.msg}")

        if not isinstance(payload, dict):
            return make_error_response(
                None,
                RpcErrorCode.INVALID_REQUEST,
                "JSON-RPC request must be a JSON object",
            )

        request_id = payload.get("id")
        if isinstance(request_id, bool) or not isinstance(request_id, int) or request_id < 0:
            return make_error_response(
                None,
                RpcErrorCode.INVALID_REQUEST,
                "Field 'id' must be a non-negative integer",
            )

        if payload.get("jsonrpc") != JSONRPC_VERSION:
            return make_error_response(
                request_id,
                RpcErrorCode.INVALID_REQUEST,
                "Field 'jsonrpc' must equal '2.0'",
            )

        method = payload.get("method")
        if not isinstance(method, str) or not method:
            return make_error_response(
                request_id,
                RpcErrorCode.INVALID_REQUEST,
                "Field 'method' must be a non-empty string",
            )

        raw_params = payload.get("params")
        if raw_params is None:
            params: dict[str, Any] = {}
        elif isinstance(raw_params, dict):
            params = raw_params
        else:
            return make_error_response(
                request_id,
                RpcErrorCode.INVALID_PARAMS,
                "Field 'params' must be a JSON object when provided",
            )

        handler = self._handlers.get(method)
        if handler is None:
            return make_error_response(
                request_id,
                RpcErrorCode.METHOD_NOT_FOUND,
                f"Unknown RPC method: {method}",
            )

        try:
            result = handler(params)
            return make_result_response(request_id, result)
        except RpcHandlerError as exc:
            return make_error_response(request_id, exc.code, exc.message, exc.data)
        except Exception as exc:
            logger.exception("Unhandled exception while executing '%s'", method)
            return make_error_response(
                request_id,
                RpcErrorCode.INTERNAL_ERROR,
                f"Internal handler error: {exc}",
            )

    def _handle_ping(self, params: dict[str, Any]) -> dict[str, Any]:
        """Respond to ``bridge.ping`` with liveness and process metadata."""
        nonce = _optional_str(params, "nonce")
        response: dict[str, Any] = {
            "status": "pong",
            "protocol_version": PROTOCOL_VERSION,
            "pid": os.getpid(),
        }
        if nonce is not None:
            response["nonce"] = nonce
        return response

    def _handle_diagnostics(self, _params: dict[str, Any]) -> dict[str, Any]:
        """Collect and return local Python and ``google-colab-cli`` diagnostics."""
        return collect_diagnostics()

    def _handle_shutdown(self, _params: dict[str, Any]) -> dict[str, Any]:
        """Mark the sidecar loop for graceful termination after detaching kernels."""
        self._telemetry_service.close_all()
        self._kernel_service.close_all()
        self.should_exit = True
        return {"status": "shutting_down"}

    def _handle_accounts_list(self, _params: dict[str, Any]) -> dict[str, Any]:
        """Return all registered account profiles and default CLI import availability."""
        return self._auth_store.list_accounts()

    def _handle_accounts_import_default_cli(self, params: dict[str, Any]) -> dict[str, Any]:
        """Import the default ``google-colab-cli`` credentials into an isolated profile."""
        label = _optional_str(params, "label")
        return self._auth_store.import_default_cli(label=label)

    def _handle_accounts_start_oauth(self, params: dict[str, Any]) -> dict[str, Any]:
        """Start an interactive browser OAuth 2.0 flow."""
        label = _require_str(params, "label")
        open_browser = _optional_bool(params, "open_browser", True)
        return self._auth_store.start_oauth(label=label, open_browser=open_browser)

    def _handle_accounts_complete_oauth(self, params: dict[str, Any]) -> dict[str, Any]:
        """Exchange the pasted OAuth 2.0 authorization code and persist the profile."""
        flow_id = _require_str(params, "flow_id")
        code = _require_str(params, "authorization_code")
        return self._auth_store.complete_oauth(flow_id=flow_id, authorization_code=code)

    def _handle_accounts_add_adc(self, params: dict[str, Any]) -> dict[str, Any]:
        """Add an Application Default Credentials (ADC) profile."""
        label = _require_str(params, "label")
        return self._auth_store.add_adc_account(label=label)

    def _handle_accounts_update_label(self, params: dict[str, Any]) -> dict[str, Any]:
        """Rename an existing account profile label."""
        account_id = _require_str(params, "account_id")
        label = _require_str(params, "label")
        return self._auth_store.update_label(account_id=account_id, label=label)

    def _handle_accounts_remove(self, params: dict[str, Any]) -> dict[str, Any]:
        """Remove an account profile along with its keyring credential and session cache."""
        account_id = _require_str(params, "account_id")
        return self._auth_store.remove_account(account_id=account_id)

    def _handle_accounts_usage(self, params: dict[str, Any]) -> dict[str, Any]:
        """Fetch Compute Unit balance and hourly burn rate for one or all accounts."""
        account_id = _optional_str(params, "account_id")
        return self._auth_store.fetch_usage(account_id=account_id)

    def _handle_sessions_list(self, params: dict[str, Any]) -> dict[str, Any]:
        """List active Colab runtimes across one or all accounts."""
        account_id = _optional_str(params, "account_id")
        return self._session_service.list_sessions(account_id=account_id)

    def _handle_sessions_create(self, params: dict[str, Any]) -> dict[str, Any]:
        """Allocate a new Colab runtime on the selected account."""
        account_id = _require_str(params, "account_id")
        accelerator = _require_str(params, "accelerator")
        name = _optional_str(params, "name")
        high_mem = _optional_bool(params, "high_mem", False)
        return self._session_service.create_session(
            account_id=account_id,
            accelerator=accelerator,
            name=name,
            high_mem=high_mem,
        )

    def _handle_sessions_stop(self, params: dict[str, Any]) -> dict[str, Any]:
        """Terminate and unassign a single Colab runtime."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        self._telemetry_service.unsubscribe(account_id=account_id, session=session)
        self._kernel_service.detach(account_id=account_id, session=session)
        return self._session_service.stop_session(account_id=account_id, session=session)

    def _handle_sessions_stop_all(self, params: dict[str, Any]) -> dict[str, Any]:
        """Terminate and unassign all active Colab runtimes."""
        account_id = _optional_str(params, "account_id")
        self._telemetry_service.unsubscribe(account_id=account_id)
        self._kernel_service.close_all()
        return self._session_service.stop_all_sessions(account_id=account_id)

    def _handle_sessions_restart_kernel(self, params: dict[str, Any]) -> dict[str, Any]:
        """Restart the Jupyter kernel for an active Colab session."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        self._kernel_service.detach(account_id=account_id, session=session)
        return self._session_service.restart_kernel(account_id=account_id, session=session)

    def _handle_sessions_web_url(self, params: dict[str, Any]) -> dict[str, Any]:
        """Generate a direct Colab Web UI reconnect URL for an active session."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        return self._session_service.web_url(account_id=account_id, session=session)

    def _handle_kernel_attach(self, params: dict[str, Any]) -> dict[str, Any]:
        """Attach to or reuse a persistent Colab kernel connection."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        return self._kernel_service.attach(account_id=account_id, session=session)

    def _handle_kernel_execute(self, params: dict[str, Any]) -> dict[str, Any]:
        """Execute a Python cell on the pooled kernel with live output streaming."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        stream_id = _require_str(params, "stream_id")
        cell_id = _require_str(params, "cell_id")
        raw_code = params.get("code")
        if not isinstance(raw_code, str):
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                "Parameter 'code' must be a string",
            )
        timeout_secs = _optional_float(params, "timeout_secs")
        return self._kernel_service.execute(
            account_id=account_id,
            session=session,
            stream_id=stream_id,
            cell_id=cell_id,
            code=raw_code,
            timeout_secs=timeout_secs,
        )

    def _handle_kernel_interrupt(self, params: dict[str, Any]) -> dict[str, Any]:
        """Interrupt a running cell via SIGINT without stopping the remote VM."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        return self._kernel_service.interrupt(account_id=account_id, session=session)

    def _handle_kernel_detach(self, params: dict[str, Any]) -> dict[str, Any]:
        """Detach a local WebSocket connection while preserving the remote VM."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        return self._kernel_service.detach(account_id=account_id, session=session)

    def _handle_telemetry_subscribe(self, params: dict[str, Any]) -> dict[str, Any]:
        """Subscribe to periodic non-blocking hardware telemetry for a session."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        interval_secs = _optional_float(params, "interval_secs")
        return self._telemetry_service.subscribe(
            account_id=account_id,
            session=session,
            interval_secs=interval_secs,
        )

    def _handle_telemetry_unsubscribe(self, params: dict[str, Any]) -> dict[str, Any]:
        """Unsubscribe one or all active hardware telemetry streams."""
        account_id = _optional_str(params, "account_id")
        session = _optional_str(params, "session")
        return self._telemetry_service.unsubscribe(
            account_id=account_id,
            session=session,
        )

    def _handle_files_list(self, params: dict[str, Any]) -> dict[str, Any]:
        """List files and subdirectories under a remote Colab VM path."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        path = _optional_str(params, "path")
        return self._files_service.list_dir(
            account_id=account_id,
            session=session,
            path=path,
        )

    def _handle_files_upload(self, params: dict[str, Any]) -> dict[str, Any]:
        """Upload a local file or directory to the remote Colab VM."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        local_path = _require_str(params, "local_path")
        remote_path = _require_str(params, "remote_path")
        transfer_id = _optional_str(params, "transfer_id")
        return self._files_service.upload(
            account_id=account_id,
            session=session,
            local_path=local_path,
            remote_path=remote_path,
            transfer_id=transfer_id,
        )

    def _handle_files_download(self, params: dict[str, Any]) -> dict[str, Any]:
        """Download a remote file to the local filesystem."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        remote_path = _require_str(params, "remote_path")
        local_path = _require_str(params, "local_path")
        transfer_id = _optional_str(params, "transfer_id")
        return self._files_service.download(
            account_id=account_id,
            session=session,
            remote_path=remote_path,
            local_path=local_path,
            transfer_id=transfer_id,
        )

    def _handle_files_delete(self, params: dict[str, Any]) -> dict[str, Any]:
        """Delete a remote file or directory on the Colab VM."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        remote_path = _require_str(params, "remote_path")
        return self._files_service.delete(
            account_id=account_id,
            session=session,
            remote_path=remote_path,
        )

    def _handle_files_read_text(self, params: dict[str, Any]) -> dict[str, Any]:
        """Read a UTF-8 remote text file for inline editing."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        remote_path = _require_str(params, "remote_path")
        return self._files_service.read_text(
            account_id=account_id,
            session=session,
            remote_path=remote_path,
        )

    def _handle_files_write_text(self, params: dict[str, Any]) -> dict[str, Any]:
        """Persist edited UTF-8 text back to a remote file."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        remote_path = _require_str(params, "remote_path")
        content = params.get("content")
        if not isinstance(content, str):
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                "Parameter 'content' must be a string",
            )
        return self._files_service.write_text(
            account_id=account_id,
            session=session,
            remote_path=remote_path,
            content=content,
        )

    def _handle_files_mkdir(self, params: dict[str, Any]) -> dict[str, Any]:
        """Create a remote directory on the Colab VM."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        remote_path = _require_str(params, "remote_path")
        return self._files_service.mkdir(
            account_id=account_id,
            session=session,
            remote_path=remote_path,
        )

    def _handle_packages_list(self, params: dict[str, Any]) -> dict[str, Any]:
        """List installed Python packages on the target Colab VM."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        return self._vm_ops_service.packages_list(
            account_id=account_id,
            session=session,
        )

    def _handle_packages_install(self, params: dict[str, Any]) -> dict[str, Any]:
        """Install Python packages with live log streaming."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        stream_id = _require_str(params, "stream_id")
        raw_pkgs = params.get("packages", [])
        if not isinstance(raw_pkgs, list) or not all(isinstance(p, str) for p in raw_pkgs):
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                "Parameter 'packages' must be a list of strings",
            )
        requirements_text = _optional_str(params, "requirements_text")
        return self._vm_ops_service.packages_install(
            account_id=account_id,
            session=session,
            packages=raw_pkgs,
            requirements_text=requirements_text,
            stream_id=stream_id,
        )

    def _handle_drive_mount(self, params: dict[str, Any]) -> dict[str, Any]:
        """Mount Google Drive at ``/content/drive`` on the target Colab VM."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        mount_point = _optional_str(params, "mount_point")
        force_remount = _optional_bool(params, "force_remount", False)
        return self._vm_ops_service.drive_mount(
            account_id=account_id,
            session=session,
            mount_point=mount_point,
            force_remount=force_remount,
        )

    def _handle_ssh_connection_info(self, params: dict[str, Any]) -> dict[str, Any]:
        """Resolve SSH availability, key status, and PTY launch command."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        return self._vm_ops_service.ssh_connection_info(
            account_id=account_id,
            session=session,
        )

    def _handle_ssh_generate_key(self, params: dict[str, Any]) -> dict[str, Any]:
        """Generate an Ed25519 SSH keypair under ``~/.ssh/id_ed25519``."""
        overwrite = _optional_bool(params, "overwrite", False)
        return self._vm_ops_service.ssh_generate_key(overwrite=overwrite)

    def _handle_shell_exec_oneshot(self, params: dict[str, Any]) -> dict[str, Any]:
        """Run a one-shot bash command via the kernel as an SSH fallback."""
        account_id = _require_str(params, "account_id")
        session = _require_str(params, "session")
        command = _require_str(params, "command")
        timeout_secs = _optional_float(params, "timeout_secs")
        return self._vm_ops_service.shell_exec_oneshot(
            account_id=account_id,
            session=session,
            command=command,
            timeout_secs=timeout_secs,
        )
