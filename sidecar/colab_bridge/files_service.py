# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Remote `/content` filesystem service backed by ``colab_cli.contents.ContentsClient``.

Provides directory listing, recursive file/directory upload and download with
progress notifications, deletion, directory creation, and UTF-8 remote text
reading/writing for in-app editing.
"""

from __future__ import annotations

import base64
import json
import logging
import posixpath
import uuid
from collections.abc import Callable
from pathlib import Path
from typing import Any

from colab_bridge.auth_store import AuthStore
from colab_bridge.kernel_service import EventEmitter
from colab_bridge.protocol import RpcErrorCode, RpcHandlerError, make_notification

logger = logging.getLogger(__name__)

DEFAULT_REMOTE_ROOT = "/content"
MAX_TEXT_EDIT_BYTES = 2 * 1024 * 1024
_PROTECTED_DELETE_PATHS = frozenset({"/", "/content", "content", ""})

ContentsClientFactory = Callable[[Any], Any]
StateStoreFactory = Callable[[str], Any]


def normalize_remote_path(raw_path: str | None) -> str:
    """Normalize a remote POSIX path under the Colab VM filesystem.

    Empty inputs default to ``/content``. Redundant slashes and relative
    segments (``..``) are resolved cleanly using ``posixpath.normpath``.
    """
    cleaned = (raw_path or "").strip().replace("\\", "/")
    if not cleaned:
        return DEFAULT_REMOTE_ROOT
    if not cleaned.startswith("/"):
        cleaned = f"/{cleaned}"
    normalized = posixpath.normpath(cleaned)
    return normalized or "/"


def _api_relative_path(remote_path: str) -> str:
    """Convert a canonical leading-slash remote path into a Jupyter Contents API path."""
    return normalize_remote_path(remote_path).lstrip("/")


def _default_contents_factory(session_state: Any) -> Any:
    """Instantiate a live ``colab_cli.contents.ContentsClient``."""
    from colab_cli.contents import ContentsClient

    return ContentsClient(session_state)


def _normalize_entry_kind(raw_type: Any) -> str:
    """Map Jupyter Contents API entry type strings to protocol enum variants."""
    text = str(raw_type or "file").lower()
    if text == "directory":
        return "directory"
    if text == "notebook":
        return "notebook"
    return "file"


def _decode_contents_bytes(payload: dict[str, Any]) -> bytes:
    """Decode raw bytes from a Jupyter Contents API ``GET ?content=1`` payload."""
    content = payload.get("content", "")
    fmt = payload.get("format")
    if fmt == "base64":
        return base64.b64decode(str(content))
    if fmt == "json":
        return json.dumps(content, indent=2).encode("utf-8")
    return str(content).encode("utf-8")


class FilesService:
    """Coordinates remote filesystem operations for active Colab runtimes."""

    def __init__(
        self,
        auth_store: AuthStore,
        event_emitter: EventEmitter | None = None,
        contents_factory: ContentsClientFactory | None = None,
        state_store_factory: StateStoreFactory | None = None,
    ) -> None:
        """Initialize the remote files service with injectable transport hooks."""
        self._auth_store = auth_store
        self._event_emitter: EventEmitter = event_emitter or (lambda _frame: None)
        self._contents_factory: ContentsClientFactory = (
            contents_factory or _default_contents_factory
        )
        self._state_store_factory: StateStoreFactory | None = state_store_factory

    def _state_store_for(self, account_id: str) -> Any:
        """Open the profile-isolated ``colab_cli.state.StateStore``."""
        if self._state_store_factory is not None:
            return self._state_store_factory(account_id)
        from colab_cli.state import StateStore

        return StateStore(path=str(self._auth_store.session_store_path(account_id)))

    def _contents_client_for(self, account_id: str, session: str) -> Any:
        """Resolve an active session and build its ``ContentsClient``."""
        store = self._state_store_for(account_id)
        local = store.get(session)
        if local is not None:
            return self._contents_factory(local)

        client = self._auth_store.create_colab_client(account_id)
        matched = next((a for a in client.list_assignments() if a.endpoint == session), None)
        if matched is None:
            raise RpcHandlerError(
                RpcErrorCode.NOT_FOUND,
                f"Session '{session}' not found on account '{account_id}'",
            )

        from colab_cli.state import SessionState

        ephemeral_state = SessionState(
            name=session,
            token=matched.runtime_proxy_info.token,
            url=matched.runtime_proxy_info.url,
            endpoint=matched.endpoint,
            token_expires_at=matched.runtime_proxy_info.expires_at(),
            variant=str(matched.variant),
            accelerator=str(matched.accelerator),
        )
        return self._contents_factory(ephemeral_state)

    def _emit_progress(
        self,
        *,
        transfer_id: str,
        direction: str,
        path: str,
        bytes_done: int,
        bytes_total: int,
        finished: bool,
    ) -> None:
        """Emit a ``file_transfer_progress`` notification over stdout."""
        frame = make_notification(
            "bridge.event",
            {
                "event": "file_transfer_progress",
                "data": {
                    "transfer_id": transfer_id,
                    "direction": direction,
                    "path": path,
                    "bytes_done": max(0, int(bytes_done)),
                    "bytes_total": max(0, int(bytes_total)),
                    "finished": finished,
                },
            },
        )
        try:
            self._event_emitter(frame)
        except Exception as exc:
            logger.warning("Failed to emit file_transfer_progress: %s", exc)

    def list_dir(
        self,
        *,
        account_id: str,
        session: str,
        path: str | None = None,
    ) -> dict[str, Any]:
        """List files and subdirectories inside ``path`` on the remote Colab VM."""
        canonical = normalize_remote_path(path)
        api_path = _api_relative_path(canonical)
        contents = self._contents_client_for(account_id, session)

        try:
            payload = contents.list_dir(api_path)
        except FileNotFoundError as exc:
            raise RpcHandlerError(RpcErrorCode.NOT_FOUND, str(exc)) from exc
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Failed to list remote path '{canonical}': {exc}",
            ) from exc

        raw_items = payload.get("content") if isinstance(payload, dict) else None
        if not isinstance(raw_items, list):
            return {"path": canonical, "entries": []}

        entries: list[dict[str, Any]] = []
        for item in raw_items:
            if not isinstance(item, dict):
                continue
            name = str(item.get("name", ""))
            if not name:
                continue
            item_path = normalize_remote_path(str(item.get("path") or f"{canonical}/{name}"))
            kind = _normalize_entry_kind(item.get("type"))
            raw_size = item.get("size")
            size = (
                int(raw_size)
                if isinstance(raw_size, int) and not isinstance(raw_size, bool)
                else None
            )
            entries.append(
                {
                    "name": name,
                    "path": item_path,
                    "kind": kind,
                    "size": size,
                    "last_modified": item.get("last_modified"),
                    "mimetype": item.get("mimetype"),
                }
            )

        entries.sort(key=lambda e: (0 if e["kind"] == "directory" else 1, e["name"].lower()))
        return {"path": canonical, "entries": entries}

    def mkdir(
        self,
        *,
        account_id: str,
        session: str,
        remote_path: str,
    ) -> dict[str, Any]:
        """Create a remote directory via Jupyter Contents API ``PUT``."""
        canonical = normalize_remote_path(remote_path)
        api_path = _api_relative_path(canonical)
        contents = self._contents_client_for(account_id, session)
        try:
            contents._request("PUT", api_path, json_data={"type": "directory"})
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Failed to create remote directory '{canonical}': {exc}",
            ) from exc
        return {"remote_path": canonical, "created": True}

    def upload(
        self,
        *,
        account_id: str,
        session: str,
        local_path: str,
        remote_path: str,
        transfer_id: str | None = None,
    ) -> dict[str, Any]:
        """Upload a local file or directory recursively to the remote Colab VM."""
        src = Path(local_path).expanduser()
        if not src.exists():
            raise RpcHandlerError(
                RpcErrorCode.NOT_FOUND,
                f"Local path does not exist: {local_path}",
            )

        canonical_remote = normalize_remote_path(remote_path)
        contents = self._contents_client_for(account_id, session)
        tx_id = transfer_id or f"up-{uuid.uuid4().hex[:8]}"

        if src.is_file():
            total_bytes = src.stat().st_size
            target_remote = canonical_remote
            if target_remote.endswith("/") or target_remote == DEFAULT_REMOTE_ROOT:
                target_remote = posixpath.join(target_remote, src.name)
            self._emit_progress(
                transfer_id=tx_id,
                direction="upload",
                path=target_remote,
                bytes_done=0,
                bytes_total=total_bytes,
                finished=False,
            )
            try:
                contents.upload(str(src), _api_relative_path(target_remote))
            except Exception as exc:
                raise RpcHandlerError(
                    RpcErrorCode.INTERNAL_ERROR,
                    f"Failed to upload '{src.name}' to '{target_remote}': {exc}",
                ) from exc
            self._emit_progress(
                transfer_id=tx_id,
                direction="upload",
                path=target_remote,
                bytes_done=total_bytes,
                bytes_total=total_bytes,
                finished=True,
            )
            return {
                "remote_path": target_remote,
                "bytes_transferred": total_bytes,
                "files_uploaded": 1,
            }

        # Recursive directory upload
        files_to_upload = [p for p in src.rglob("*") if p.is_file()]
        total_bytes = sum(p.stat().st_size for p in files_to_upload)
        root_remote = posixpath.join(canonical_remote, src.name)
        self._ensure_remote_dir(contents, root_remote)

        bytes_done = 0
        uploaded_count = 0
        created_dirs: set[str] = {root_remote}

        for local_file in files_to_upload:
            rel_posix = local_file.relative_to(src).as_posix()
            target_file_remote = posixpath.join(root_remote, rel_posix)
            parent_remote = posixpath.dirname(target_file_remote)
            if parent_remote not in created_dirs:
                self._ensure_remote_dir(contents, parent_remote)
                created_dirs.add(parent_remote)

            file_size = local_file.stat().st_size
            self._emit_progress(
                transfer_id=tx_id,
                direction="upload",
                path=target_file_remote,
                bytes_done=bytes_done,
                bytes_total=total_bytes,
                finished=False,
            )
            try:
                contents.upload(str(local_file), _api_relative_path(target_file_remote))
            except Exception as exc:
                raise RpcHandlerError(
                    RpcErrorCode.INTERNAL_ERROR,
                    f"Failed to upload '{rel_posix}': {exc}",
                ) from exc
            bytes_done += file_size
            uploaded_count += 1

        self._emit_progress(
            transfer_id=tx_id,
            direction="upload",
            path=root_remote,
            bytes_done=bytes_done,
            bytes_total=total_bytes,
            finished=True,
        )
        return {
            "remote_path": root_remote,
            "bytes_transferred": bytes_done,
            "files_uploaded": uploaded_count,
        }

    def _ensure_remote_dir(self, contents: Any, remote_dir: str) -> None:
        """Ensure every segment of ``remote_dir`` exists on the remote runtime."""
        parts = _api_relative_path(remote_dir).split("/")
        current = ""
        for part in parts:
            if not part:
                continue
            current = f"{current}/{part}" if current else part
            try:
                contents._request("PUT", current, json_data={"type": "directory"})
            except Exception as exc:
                logger.debug("Directory creation skipped for '%s': %s", current, exc)

    def download(
        self,
        *,
        account_id: str,
        session: str,
        remote_path: str,
        local_path: str,
        transfer_id: str | None = None,
    ) -> dict[str, Any]:
        """Download a single remote file to ``local_path`` with progress events."""
        canonical_remote = normalize_remote_path(remote_path)
        dest = Path(local_path).expanduser()
        dest.parent.mkdir(parents=True, exist_ok=True)
        contents = self._contents_client_for(account_id, session)
        tx_id = transfer_id or f"dl-{uuid.uuid4().hex[:8]}"

        self._emit_progress(
            transfer_id=tx_id,
            direction="download",
            path=canonical_remote,
            bytes_done=0,
            bytes_total=0,
            finished=False,
        )
        try:
            contents.download(_api_relative_path(canonical_remote), str(dest))
        except FileNotFoundError as exc:
            raise RpcHandlerError(RpcErrorCode.NOT_FOUND, str(exc)) from exc
        except IsADirectoryError as exc:
            raise RpcHandlerError(RpcErrorCode.INVALID_PARAMS, str(exc)) from exc
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Failed to download '{canonical_remote}': {exc}",
            ) from exc

        size = dest.stat().st_size if dest.exists() else 0
        self._emit_progress(
            transfer_id=tx_id,
            direction="download",
            path=canonical_remote,
            bytes_done=size,
            bytes_total=size,
            finished=True,
        )
        return {
            "local_path": str(dest),
            "bytes_transferred": size,
        }

    def delete(
        self,
        *,
        account_id: str,
        session: str,
        remote_path: str,
    ) -> dict[str, Any]:
        """Delete a remote file or directory while protecting root mount paths."""
        canonical = normalize_remote_path(remote_path)
        if canonical in _PROTECTED_DELETE_PATHS:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                f"Refusing to delete protected root path '{canonical}'",
            )

        contents = self._contents_client_for(account_id, session)
        try:
            contents.rm(_api_relative_path(canonical))
        except FileNotFoundError as exc:
            raise RpcHandlerError(RpcErrorCode.NOT_FOUND, str(exc)) from exc
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Failed to delete '{canonical}': {exc}",
            ) from exc
        return {"remote_path": canonical, "deleted": True}

    def read_text(
        self,
        *,
        account_id: str,
        session: str,
        remote_path: str,
    ) -> dict[str, Any]:
        """Read a UTF-8 remote text file for editing inside the desktop studio."""
        canonical = normalize_remote_path(remote_path)
        contents = self._contents_client_for(account_id, session)
        try:
            payload = contents._request(
                "GET",
                _api_relative_path(canonical),
                params={"content": "1", "type": "file", "format": "base64"},
            )
        except FileNotFoundError as exc:
            raise RpcHandlerError(RpcErrorCode.NOT_FOUND, str(exc)) from exc
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Failed to read remote file '{canonical}': {exc}",
            ) from exc

        if isinstance(payload, dict) and payload.get("type") == "directory":
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                f"Cannot open directory '{canonical}' as a text file",
            )

        # Jupytext can serve Markdown and scripts as synthetic notebooks. Never
        # let a save replace the source file with that converted representation.
        if not isinstance(payload, dict) or payload.get("content") is None or (
            not canonical.lower().endswith(".ipynb")
            and (payload.get("type") == "notebook" or payload.get("format") == "json")
        ):
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                f"Could not read the original source of '{canonical}' safely.",
            )
        raw_bytes = _decode_contents_bytes(payload)
        if len(raw_bytes) > MAX_TEXT_EDIT_BYTES:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                f"File '{canonical}' exceeds the {MAX_TEXT_EDIT_BYTES // (1024 * 1024)} MiB "
                "in-app editor limit. Download it locally instead.",
            )
        try:
            text = raw_bytes.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                f"File '{canonical}' is not valid UTF-8 text and cannot be edited inline.",
            ) from exc

        return {
            "remote_path": canonical,
            "content": text,
            "size": len(raw_bytes),
            "mimetype": payload.get("mimetype") if isinstance(payload, dict) else None,
        }

    def write_text(
        self,
        *,
        account_id: str,
        session: str,
        remote_path: str,
        content: str,
    ) -> dict[str, Any]:
        """Save UTF-8 text back to a remote file via Jupyter Contents API."""
        canonical = normalize_remote_path(remote_path)
        api_path = _api_relative_path(canonical)
        raw_bytes = content.encode("utf-8")
        b64_content = base64.b64encode(raw_bytes).decode("ascii")
        filename = posixpath.basename(canonical)
        payload = {
            "name": filename,
            "path": api_path,
            "type": "file",
            "format": "base64",
            "content": b64_content,
            "chunk": 1,
        }

        contents = self._contents_client_for(account_id, session)
        try:
            contents._request("PUT", api_path, json_data=payload)
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"Failed to save remote file '{canonical}': {exc}",
            ) from exc

        return {
            "remote_path": canonical,
            "bytes_written": len(raw_bytes),
        }
