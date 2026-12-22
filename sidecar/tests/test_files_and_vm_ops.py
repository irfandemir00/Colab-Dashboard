# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Unit and edge-case tests for ``FilesService`` and ``VmOpsService``."""

from __future__ import annotations

import base64
import json
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from unittest.mock import Mock

import pytest
from colab_cli.runtime import ColabRuntime
from colab_cli.state import SessionState, StateStore

from colab_bridge.auth_store import AuthStore
from colab_bridge.files_service import FilesService, normalize_remote_path
from colab_bridge.kernel_service import KernelService
from colab_bridge.protocol import RpcErrorCode, RpcHandlerError
from colab_bridge.ssh_proxy import proxy_command, run_proxy
from colab_bridge.vm_ops_service import VmOpsService, _build_drive_mount_code, _extract_marked_json


@dataclass
class _FakeLocalSession:
    name: str
    url: str = "https://runtime.test"
    token: str = "tok"
    endpoint: str = "m-s-test"
    kernel_id: str | None = "k-1"
    session_id: str | None = "s-1"


class _FakeStateStore:
    def __init__(self, sessions: dict[str, _FakeLocalSession]) -> None:
        self._sessions = sessions

    def get(self, name: str) -> _FakeLocalSession | None:
        return self._sessions.get(name)

    def add(self, session: _FakeLocalSession) -> None:
        self._sessions[session.name] = session


class _FakeContentsClient:
    """In-memory fake matching ``colab_cli.contents.ContentsClient``."""

    def __init__(self) -> None:
        self.dirs: set[str] = {"content", "content/sample_data"}
        self.files: dict[str, bytes] = {
            "content/train.py": b"print('hello')\n",
            "content/bin.dat": b"\xff\xfe\x00\x01",
        }

    def list_dir(self, path: str) -> dict[str, Any]:
        clean = path.strip("/")
        if clean not in self.dirs:
            raise FileNotFoundError(f"Not found: {path}")
        items: list[dict[str, Any]] = []
        prefix = f"{clean}/" if clean else ""
        seen: set[str] = set()
        for d in sorted(self.dirs):
            if d.startswith(prefix) and d != clean:
                rest = d[len(prefix) :]
                if "/" not in rest and rest not in seen:
                    seen.add(rest)
                    items.append({"name": rest, "path": d, "type": "directory"})
        for fpath, data in sorted(self.files.items()):
            if fpath.startswith(prefix):
                rest = fpath[len(prefix) :]
                if "/" not in rest:
                    items.append(
                        {
                            "name": rest,
                            "path": fpath,
                            "type": "file",
                            "size": len(data),
                            "mimetype": "text/x-python" if rest.endswith(".py") else None,
                        }
                    )
        return {"name": clean.split("/")[-1], "path": clean, "type": "directory", "content": items}

    def upload(self, local_path: str, remote_path: str) -> dict[str, Any]:
        clean = remote_path.strip("/")
        self.files[clean] = Path(local_path).read_bytes()
        return {"path": clean}

    def download(self, remote_path: str, local_path: str) -> None:
        clean = remote_path.strip("/")
        if clean in self.dirs:
            raise IsADirectoryError(f"Cannot download directory: {remote_path}")
        if clean not in self.files:
            raise FileNotFoundError(f"Not found: {remote_path}")
        Path(local_path).write_bytes(self.files[clean])

    def rm(self, remote_path: str) -> None:
        clean = remote_path.strip("/")
        if clean in self.files:
            del self.files[clean]
            return
        if clean in self.dirs:
            self.dirs.remove(clean)
            return
        raise FileNotFoundError(f"Not found: {remote_path}")

    def _request(
        self,
        method: str,
        path: str,
        params: dict[str, Any] | None = None,
        json_data: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        clean = path.strip("/")
        if method == "PUT" and json_data:
            if json_data.get("type") == "directory":
                self.dirs.add(clean)
                return {"path": clean, "type": "directory"}
            raw = base64.b64decode(json_data["content"])
            self.files[clean] = raw
            return {"path": clean, "type": "file"}
        if method == "GET":
            if clean in self.dirs:
                return {"path": clean, "type": "directory"}
            if clean not in self.files:
                raise FileNotFoundError(f"Not found: {path}")
            return {
                "path": clean,
                "type": "file",
                "format": "base64",
                "content": base64.b64encode(self.files[clean]).decode("ascii"),
                "mimetype": "text/plain",
            }
        raise AssertionError(f"Unexpected method {method}")


class _FakeAuthStore:
    def __init__(self, imported: bool = True) -> None:
        self._imported = imported

    def get_profile(self, _account_id: str) -> dict[str, Any]:
        return {"id": _account_id, "imported_from_default_cli": self._imported}


class _FakeSessionService:
    def web_url(self, _account_id: str, _session: str) -> dict[str, str]:
        return {
            "url": "https://colab.research.google.com/notebooks/empty.ipynb?dbu=%2Ftun%2Fm%2Fep"
        }


class _FakeRuntime(ColabRuntime):
    """Keep the installed runtime's execute_code and output conversion intact."""

    def __init__(self, responder: Any) -> None:
        super().__init__(url="https://runtime.test", token="test")
        self._kernel_client = object()
        self._responder = responder

    def _execute_streaming(
        self, code: str, output_hook: Any, timeout: float | None
    ) -> dict[str, Any]:
        compile(code, "<vm-helper>", "exec")
        for line in self._responder(code):
            output_hook(
                {"header": {"msg_type": "stream"}, "content": {"name": "stdout", "text": line}}
            )
        return {"content": {"status": "ok"}}

    def stop(self, shutdown_kernel: bool = False) -> None:
        return None


def test_markdown_editor_requests_original_bytes() -> None:
    store = _FakeStateStore({"gpu-1": _FakeLocalSession(name="gpu-1")})
    contents = _FakeContentsClient()
    path = "content/sample_data/README.md"
    original = "# Örnek\r\n\r\n**Markdown**\n"
    contents.files[path] = original.encode()
    request = Mock(wraps=contents._request)
    contents._request = request
    service = FilesService(
        auth_store=_FakeAuthStore(),
        contents_factory=lambda _: contents,
        state_store_factory=lambda _: store,
    )
    args = dict(account_id="p1", session="gpu-1", remote_path="/" + path)
    assert service.read_text(**args)["content"] == original
    request.assert_called_once_with(
        "GET", path, params={"content": "1", "type": "file", "format": "base64"}
    )
    request.return_value = {"type": "notebook", "format": "json", "content": {"nbformat": 4}}
    with pytest.raises(RpcHandlerError, match="original source"):
        service.read_text(**args)
    assert contents.files[path] == original.encode()


def test_proxy_uses_selected_account_only(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    auth = AuthStore(state_dir=tmp_path)
    auth._save_profiles([{"id": "a"}, {"id": "b"}])
    name = "shared & name"
    for account in ("a", "b"):
        state = StateStore(path=str(auth.session_store_path(account)))
        state.add(SessionState(name=name, endpoint=account, token="secret", url="https://test"))
    bridge = Mock(return_value=0)
    monkeypatch.setattr("colab_cli.commands.ssh._run_proxy_bridge", bridge)
    assert run_proxy(auth, "b", name, "interactive") == 0
    assert bridge.call_args.args[0].endpoint == "b"
    assert bridge.call_args.kwargs["rm"] is False
    cmd = proxy_command("b", name, "interactive")
    assert name not in cmd and "secret" not in cmd


def test_files_service_list_upload_download_edit_and_guards(tmp_path: Path) -> None:
    """Verify full FilesService CRUD lifecycle, progress events, and safety guards."""
    assert normalize_remote_path("") == "/content"
    assert normalize_remote_path("content//sub/../train.py") == "/content/train.py"

    fake_contents = _FakeContentsClient()
    events: list[dict[str, Any]] = []
    store = _FakeStateStore({"gpu-1": _FakeLocalSession(name="gpu-1")})
    service = FilesService(
        auth_store=_FakeAuthStore(),
        event_emitter=events.append,
        contents_factory=lambda _state: fake_contents,
        state_store_factory=lambda _acct: store,
    )

    listed = service.list_dir(account_id="p1", session="gpu-1", path="/content")
    assert listed["path"] == "/content"
    assert [e["name"] for e in listed["entries"]] == ["sample_data", "bin.dat", "train.py"]
    assert listed["entries"][0]["kind"] == "directory"

    # Mkdir + upload local file + upload directory recursively
    mk = service.mkdir(account_id="p1", session="gpu-1", remote_path="/content/models")
    assert mk == {"remote_path": "/content/models", "created": True}

    local_file = tmp_path / "weights.txt"
    local_file.write_text("abc123", encoding="utf-8")
    up = service.upload(
        account_id="p1",
        session="gpu-1",
        local_path=str(local_file),
        remote_path="/content/models/weights.txt",
        transfer_id="tx-up",
    )
    assert up["files_uploaded"] == 1
    assert up["bytes_transferred"] == 6
    assert any(
        ev["params"]["event"] == "file_transfer_progress" and ev["params"]["data"]["finished"]
        for ev in events
    )

    # Download file
    dl_dest = tmp_path / "out" / "weights_dl.txt"
    dl = service.download(
        account_id="p1",
        session="gpu-1",
        remote_path="/content/models/weights.txt",
        local_path=str(dl_dest),
        transfer_id="tx-dl",
    )
    assert dl["bytes_transferred"] == 6
    assert dl_dest.read_text(encoding="utf-8") == "abc123"

    # Read/Write UTF-8 text
    read_res = service.read_text(account_id="p1", session="gpu-1", remote_path="/content/train.py")
    assert "print('hello')" in read_res["content"]
    write_res = service.write_text(
        account_id="p1",
        session="gpu-1",
        remote_path="/content/train.py",
        content="print('updated')\n",
    )
    assert write_res["bytes_written"] == len("print('updated')\n")
    assert fake_contents.files["content/train.py"] == b"print('updated')\n"

    # Binary file rejected for inline editing
    with pytest.raises(RpcHandlerError) as bin_exc:
        service.read_text(account_id="p1", session="gpu-1", remote_path="/content/bin.dat")
    assert bin_exc.value.code == RpcErrorCode.INVALID_PARAMS

    # Protected root deletion rejected
    with pytest.raises(RpcHandlerError) as root_exc:
        service.delete(account_id="p1", session="gpu-1", remote_path="/content")
    assert root_exc.value.code == RpcErrorCode.INVALID_PARAMS

    # Normal delete succeeds
    del_res = service.delete(
        account_id="p1", session="gpu-1", remote_path="/content/models/weights.txt"
    )
    assert del_res == {"remote_path": "/content/models/weights.txt", "deleted": True}


@pytest.mark.parametrize(
    ("mounted", "force", "error", "expected"),
    [
        (True, False, None, "already_mounted"),
        (True, True, None, "mounted"),
        (False, False, None, "auth_required"),
        (False, False, "OAuth required", "auth_required"),
        (False, False, "I/O error", "failed"),
    ],
)
def test_generated_drive_script(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    mounted: bool,
    force: bool,
    error: str | None,
    expected: str,
) -> None:
    target = tmp_path / "user's drive"
    if mounted:
        (target / "MyDrive").mkdir(parents=True)
    mount = Mock(side_effect=RuntimeError(error) if error else None)
    fake_colab = SimpleNamespace(drive=SimpleNamespace(mount=mount))
    monkeypatch.setitem(sys.modules, "google.colab", fake_colab)
    exec(_build_drive_mount_code(str(target), force), {})
    result = _extract_marked_json(capsys.readouterr().out)
    assert result is not None
    assert result["status"] == expected
    assert result["mount_point"] == str(target)
    if mounted and not force:
        mount.assert_not_called()
    else:
        mount.assert_called_once_with(str(target), force_remount=force)


def test_shell_reports_kernel_reply_error(monkeypatch: pytest.MonkeyPatch) -> None:
    """A failed kernel reply without stream output must not look like exit code zero."""
    runtime = _FakeRuntime(lambda _: [])
    reply = {"content": {"status": "error", "ename": "RuntimeError", "evalue": "failed"}}
    monkeypatch.setattr(runtime, "_execute_streaming", lambda *_: reply)
    store = _FakeStateStore({"gpu-1": _FakeLocalSession(name="gpu-1")})
    auth = _FakeAuthStore()
    kernel = KernelService(
        auth_store=auth,
        runtime_factory=lambda **_kw: runtime,
        state_store_factory=lambda _: store,
    )
    service = VmOpsService(auth, _FakeSessionService(), kernel)
    with pytest.raises(RpcHandlerError, match="RuntimeError: failed"):
        service.shell_exec_oneshot(account_id="p1", session="gpu-1", command="ls")


def test_vm_ops_packages_drive_shell_and_ssh(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """Verify packages list/install streaming, Drive mount fallback, shell oneshot, and SSH info."""
    events: list[dict[str, Any]] = []
    store = _FakeStateStore({"gpu-1": _FakeLocalSession(name="gpu-1")})

    def _responder(code: str) -> list[str]:
        if "importlib.metadata" in code:
            payload = {
                "installer": "uv",
                "packages": [{"name": "einops", "version": "0.8.1"}],
            }
            return [f"__COLAB_VM_OPS_JSON__:{json.dumps(payload)}\n"]
        if "uv', 'pip', 'install" in code:
            return [
                "$ uv pip install --system einops\n",
                "Installed 1 package in 42ms\n",
                '__COLAB_VM_OPS_JSON__:{"installer": "uv", "exit_code": 0}\n',
            ]
        if "google.colab" in code:
            payload = {
                "status": "auth_required",
                "mount_point": "/content/drive",
                "message": "Drive auth required",
            }
            return [f"__COLAB_VM_OPS_JSON__:{json.dumps(payload)}\n"]
        if "/bin/bash" in code:
            payload = {
                "stdout": "sample_data\ntrain.py\n",
                "stderr": "",
                "exit_code": 0,
                "duration_ms": 12,
            }
            return [f"__COLAB_VM_OPS_JSON__:{json.dumps(payload)}\n"]
        return []

    kernel_svc = KernelService(
        auth_store=_FakeAuthStore(),
        event_emitter=events.append,
        runtime_factory=lambda **_kw: _FakeRuntime(_responder),
        state_store_factory=lambda _acct: store,
    )

    ssh_dir = tmp_path / ".ssh"
    ssh_dir.mkdir()

    def _fake_run(argv: list[str], **_kwargs: Any) -> subprocess.CompletedProcess[str]:
        priv = Path(argv[-1])
        priv.write_text("PRIVATE", encoding="utf-8")
        priv.with_suffix(".pub").write_text("ssh-ed25519 AAAA test", encoding="utf-8")
        return subprocess.CompletedProcess(argv, 0, stdout="ok", stderr="")

    vm_ops = VmOpsService(
        auth_store=_FakeAuthStore(imported=False),
        session_service=_FakeSessionService(),
        kernel_service=kernel_svc,
        event_emitter=events.append,
        ssh_dir=ssh_dir,
        subprocess_runner=_fake_run,
    )

    pkgs = vm_ops.packages_list(account_id="p1", session="gpu-1")
    assert pkgs["installer"] == "uv"
    assert pkgs["packages"] == [{"name": "einops", "version": "0.8.1"}]

    install_res = vm_ops.packages_install(
        account_id="p1",
        session="gpu-1",
        packages=["einops"],
        requirements_text=None,
        stream_id="pkg-stream-1",
    )
    assert install_res["success"] is True
    assert install_res["installer"] == "uv"
    log_lines = [
        ev["params"]["data"]["line"] for ev in events if ev["params"]["event"] == "package_log"
    ]
    assert log_lines == ["$ uv pip install --system einops", "Installed 1 package in 42ms"]

    drive_res = vm_ops.drive_mount(account_id="p1", session="gpu-1")
    assert drive_res["status"] == "auth_required"
    assert drive_res["auth_url"] is not None

    shell_res = vm_ops.shell_exec_oneshot(account_id="p1", session="gpu-1", command="ls")
    assert shell_res["exit_code"] == 0
    assert "train.py" in shell_res["stdout"]

    # SSH connection info before and after generating key
    monkeypatch.setattr("shutil.which", lambda name: f"/usr/bin/{name}")
    info_before = vm_ops.ssh_connection_info(account_id="p1", session="gpu-1")
    assert info_before["ssh_available"] is True
    assert info_before["has_ssh_key"] is False
    assert info_before["can_launch_pty"] is False

    gen_res = vm_ops.ssh_generate_key(overwrite=False)
    assert gen_res["created"] is True
    assert Path(gen_res["public_key_path"]).is_file()

    info_after = vm_ops.ssh_connection_info(account_id="p1", session="gpu-1")
    assert info_after["has_ssh_key"] is True
    assert info_after["can_launch_pty"] is True
    assert info_after["program"] == "/usr/bin/ssh"
    assert "root@colab-runtime" in info_after["args"]
    assert "ProxyCommand=" + proxy_command("p1", "gpu-1", "interactive") in info_after["args"]
