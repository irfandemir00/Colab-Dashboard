# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Remote VM operations: Python package manager, Google Drive mount, SSH
connection resolution/keygen, and structured one-shot shell fallback.
"""

from __future__ import annotations

import json
import logging
import re
import shutil
import subprocess
import sys
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

from colab_bridge.auth_store import AuthStore
from colab_bridge.kernel_service import EventEmitter, KernelService
from colab_bridge.protocol import RpcErrorCode, RpcHandlerError, make_notification
from colab_bridge.session_service import SessionService

logger = logging.getLogger(__name__)

DEFAULT_SHELL_TIMEOUT_SECS: float = 60.0
DEFAULT_INSTALL_TIMEOUT_SECS: float = 600.0
DEFAULT_DRIVE_MOUNT_POINT: str = "/content/drive"

_JSON_RESULT_MARKER = "__COLAB_VM_OPS_JSON__:"
_URL_RE = re.compile(r"https://[^\s\"'<>]+")

SubprocessRunner = Callable[..., subprocess.CompletedProcess[str]]


def _find_ssh_public_key(ssh_dir: Path | None = None) -> Path | None:
    """Locate a compatible Ed25519 or ECDSA public key under ``~/.ssh``."""
    base = ssh_dir or (Path.home() / ".ssh")
    for name in ("id_ed25519.pub", "id_ecdsa.pub"):
        candidate = base / name
        if candidate.is_file():
            return candidate
    return None


def _extract_marked_json(raw_output: str) -> dict[str, Any] | None:
    """Extract the last JSON object prefixed by ``_JSON_RESULT_MARKER``."""
    for line in reversed(raw_output.splitlines()):
        stripped = line.strip()
        if stripped.startswith(_JSON_RESULT_MARKER):
            payload = stripped[len(_JSON_RESULT_MARKER) :].strip()
            try:
                parsed = json.loads(payload)
            except json.JSONDecodeError:
                return None
            if isinstance(parsed, dict):
                return parsed
    return None


def _build_packages_list_code() -> str:
    """Build remote Python code enumerating installed distributions and installer."""
    return (
        "import importlib.metadata as _im, json as _json, shutil as _shutil\n"
        "_pkgs = []\n"
        "for _d in _im.distributions():\n"
        "    _n = _d.metadata.get('Name') or getattr(_d, 'name', None)\n"
        "    if _n:\n"
        "        _pkgs.append({'name': str(_n), 'version': str(_d.version)})\n"
        "_pkgs.sort(key=lambda _x: _x['name'].lower())\n"
        "_inst = 'uv' if _shutil.which('uv') else 'pip'\n"
        f"print('{_JSON_RESULT_MARKER}' + _json.dumps({{'installer': _inst, 'packages': _pkgs}}))\n"
    )


def _build_packages_install_code(packages: list[str], requirements_text: str | None) -> str:
    """Build remote Python code installing packages via ``uv`` with ``pip`` fallback."""
    pkgs_json = json.dumps(packages)
    req_json = json.dumps(requirements_text)
    return (
        "import json as _json, os as _os, shutil as _shutil, subprocess as _sp, "
        "sys as _sys, tempfile as _tf\n"
        f"_pkgs = _json.loads({pkgs_json!r})\n"
        f"_req_text = _json.loads({req_json!r})\n"
        "_req_path = None\n"
        "try:\n"
        "    if _req_text and _req_text.strip():\n"
        "        _fd, _req_path = _tf.mkstemp(prefix='colab_req_', suffix='.txt')\n"
        "        with _os.fdopen(_fd, 'w', encoding='utf-8') as _f:\n"
        "            _f.write(_req_text)\n"
        "    _has_uv = _shutil.which('uv') is not None\n"
        "    _inst = 'uv' if _has_uv else 'pip'\n"
        "    _cmd = ['uv', 'pip', 'install', '--system'] if _has_uv "
        "else [_sys.executable, '-m', 'pip', 'install']\n"
        "    if _req_path:\n"
        "        _cmd.extend(['-r', _req_path])\n"
        "    _cmd.extend(_pkgs)\n"
        "    print(f'$ {\" \".join(_cmd)}', flush=True)\n"
        "    _p = _sp.Popen(_cmd, stdout=_sp.PIPE, stderr=_sp.STDOUT, text=True, bufsize=1)\n"
        "    assert _p.stdout is not None\n"
        "    for _line in _p.stdout:\n"
        "        print(_line, end='', flush=True)\n"
        "    _rc = _p.wait()\n"
        "    if _rc != 0 and _has_uv:\n"
        "        print('uv failed; retrying with pip fallback...', flush=True)\n"
        "        _inst = 'pip'\n"
        "        _fallback = [_sys.executable, '-m', 'pip', 'install']\n"
        "        if _req_path:\n"
        "            _fallback.extend(['-r', _req_path])\n"
        "        _fallback.extend(_pkgs)\n"
        "        _p2 = _sp.Popen(_fallback, stdout=_sp.PIPE, stderr=_sp.STDOUT, text=True, "
        "bufsize=1)\n"
        "        assert _p2.stdout is not None\n"
        "        for _line in _p2.stdout:\n"
        "            print(_line, end='', flush=True)\n"
        "        _rc = _p2.wait()\n"
        f"    print('{_JSON_RESULT_MARKER}' + "
        "_json.dumps({'installer': _inst, 'exit_code': _rc}), flush=True)\n"
        "finally:\n"
        "    if _req_path and _os.path.exists(_req_path):\n"
        "        _os.remove(_req_path)\n"
    )


def _build_drive_mount_code(mount_point: str, force_remount: bool) -> str:
    """Build remote Python code to check or mount Google Drive cleanly."""
    mp_json = json.dumps(mount_point)
    force_flag = "True" if force_remount else "False"
    return (
        "import json as _json, os as _os\n"
        f"_mp = _json.loads({mp_json!r})\n"
        f"_force = {force_flag}\n"
        "if not _force and _os.path.isdir(_os.path.join(_mp, 'MyDrive')):\n"
        f"    print('{_JSON_RESULT_MARKER}' + _json.dumps({{'status': 'already_mounted', "
        "'mount_point': _mp, 'message': f'Google Drive is already mounted at {_mp}'}}))\n"
        "else:\n"
        "    try:\n"
        "        from google.colab import drive as _drive\n"
        "        _drive.mount(_mp, force_remount=_force)\n"
        "        if _os.path.isdir(_os.path.join(_mp, 'MyDrive')):\n"
        f"            print('{_JSON_RESULT_MARKER}' + _json.dumps({{'status': 'mounted', "
        "'mount_point': _mp, 'message': f'Google Drive mounted at {_mp}'}}))\n"
        "        else:\n"
        f"            print('{_JSON_RESULT_MARKER}' + _json.dumps({{'status': 'auth_required', "
        "'mount_point': _mp, 'message': 'Drive authorization required in Colab Web UI.'}}))\n"
        "    except Exception as _exc:\n"
        "        _msg = str(_exc)\n"
        "        _needs_auth = any(k in _msg.lower() for k in "
        "('auth', 'credential', 'browser', 'frontend', 'oauth', 'timeout', 'not supported'))\n"
        "        _st = 'auth_required' if _needs_auth else 'failed'\n"
        f"        print('{_JSON_RESULT_MARKER}' + _json.dumps({{'status': _st, "
        "'mount_point': _mp, 'message': _msg}}))\n"
    )


def _build_shell_oneshot_code(command: str, timeout_secs: float) -> str:
    """Build remote Python code executing a one-shot bash command in ``/content``."""
    cmd_json = json.dumps(command)
    return (
        "import json as _json, os as _os, subprocess as _sp, time as _time\n"
        f"_cmd = _json.loads({cmd_json!r})\n"
        "_cwd = '/content' if _os.path.isdir('/content') else _os.getcwd()\n"
        "_t0 = _time.monotonic()\n"
        "try:\n"
        f"    _r = _sp.run(['/bin/bash', '-lc', _cmd], cwd=_cwd, capture_output=True, text=True, "
        f"timeout={float(timeout_secs)!r})\n"
        "    _dur = int((_time.monotonic() - _t0) * 1000)\n"
        "    _res = {'stdout': _r.stdout, 'stderr': _r.stderr, 'exit_code': _r.returncode, "
        "'duration_ms': _dur}\n"
        "except _sp.TimeoutExpired as _exc:\n"
        "    _dur = int((_time.monotonic() - _t0) * 1000)\n"
        "    _out = _exc.stdout.decode('utf-8', 'replace') if isinstance(_exc.stdout, bytes) "
        "else (_exc.stdout or '')\n"
        "    _err = _exc.stderr.decode('utf-8', 'replace') if isinstance(_exc.stderr, bytes) "
        "else (_exc.stderr or '')\n"
        "    _res = {'stdout': _out, 'stderr': _err + '\\nCommand timed out.', 'exit_code': 124, "
        "'duration_ms': _dur}\n"
        f"print('{_JSON_RESULT_MARKER}' + _json.dumps(_res))\n"
    )


class VmOpsService:
    """Handles package management, Drive mounting, SSH launch resolution, and shell fallback."""

    def __init__(
        self,
        auth_store: AuthStore,
        session_service: SessionService,
        kernel_service: KernelService,
        event_emitter: EventEmitter | None = None,
        ssh_dir: Path | None = None,
        subprocess_runner: SubprocessRunner | None = None,
    ) -> None:
        """Initialize the VM operations service with injectable dependencies."""
        self._auth_store = auth_store
        self._session_service = session_service
        self._kernel_service = kernel_service
        self._event_emitter: EventEmitter = event_emitter or (lambda _frame: None)
        self._ssh_dir = ssh_dir
        self._subprocess_runner: SubprocessRunner = subprocess_runner or subprocess.run

    def _emit_package_log(self, stream_id: str, line: str, *, is_stderr: bool = False) -> None:
        """Emit a single live installer log line over stdout."""
        frame = make_notification(
            "bridge.event",
            {
                "event": "package_log",
                "data": {
                    "stream_id": stream_id,
                    "line": line,
                    "is_stderr": is_stderr,
                },
            },
        )
        try:
            self._event_emitter(frame)
        except Exception as exc:
            logger.warning("Failed to emit package_log event: %s", exc)

    def _run_kernel_capture(
        self,
        *,
        account_id: str,
        session: str,
        code: str,
        timeout_secs: float,
        on_line: Callable[[str, bool], None] | None = None,
    ) -> str:
        """Execute helper Python code on the pooled kernel and capture stdout/stderr."""
        def _forward_output(output: dict[str, Any]) -> None:
            if on_line is None or output.get("output_type") != "stream":
                return
            for line in output.get("text", "").splitlines():
                if not line.startswith(_JSON_RESULT_MARKER):
                    on_line(line, output.get("name") == "stderr")

        with self._kernel_service._execution_channel(account_id, session) as pooled:
            try:
                outputs = pooled.runtime.execute_code(
                    code, allow_stdin=False, timeout=timeout_secs, output_hook=_forward_output
                )
            except TimeoutError as exc:
                raise RpcHandlerError(RpcErrorCode.OPERATION_TIMEOUT, str(exc)) from exc

        # execute_code may append a kernel error after the last streamed output.
        chunks: list[str] = []
        for output in outputs:
            if output.get("output_type") == "error":
                message = f"{output.get('ename', 'Error')}: {output.get('evalue', '')}"
                if on_line is not None:
                    on_line(message, True)
                raise RpcHandlerError(RpcErrorCode.INTERNAL_ERROR, message)
            if output.get("output_type") == "stream":
                chunks.append(output.get("text", ""))
        return "".join(chunks)

    def packages_list(self, *, account_id: str, session: str) -> dict[str, Any]:
        """List installed Python packages and preferred installer on the remote VM."""
        raw = self._run_kernel_capture(
            account_id=account_id,
            session=session,
            code=_build_packages_list_code(),
            timeout_secs=30.0,
        )
        parsed = _extract_marked_json(raw)
        if parsed is None:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                "Failed to parse installed packages list from remote VM",
            )
        return {
            "packages": parsed.get("packages", []),
            "installer": parsed.get("installer", "pip"),
        }

    def packages_install(
        self,
        *,
        account_id: str,
        session: str,
        packages: list[str],
        requirements_text: str | None,
        stream_id: str,
    ) -> dict[str, Any]:
        """Install Python packages via ``uv`` (with ``pip`` fallback) streaming live logs."""
        cleaned_pkgs = [p.strip() for p in packages if p.strip()]
        has_req = bool(requirements_text and requirements_text.strip())
        if not cleaned_pkgs and not has_req:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                "Provide at least one package specifier or non-empty requirements.txt content",
            )

        def _forward_line(line: str, is_stderr: bool) -> None:
            self._emit_package_log(stream_id, line, is_stderr=is_stderr)

        raw = self._run_kernel_capture(
            account_id=account_id,
            session=session,
            code=_build_packages_install_code(cleaned_pkgs, requirements_text),
            timeout_secs=DEFAULT_INSTALL_TIMEOUT_SECS,
            on_line=_forward_line,
        )
        parsed = _extract_marked_json(raw) or {"installer": "pip", "exit_code": 1}
        exit_code = int(parsed.get("exit_code", 1))
        installer = str(parsed.get("installer", "pip"))
        success = exit_code == 0
        summary = (
            f"Installed packages successfully via {installer}."
            if success
            else f"Package installation failed via {installer} (exit code {exit_code})."
        )
        return {
            "success": success,
            "installer": installer,
            "exit_code": exit_code,
            "summary": summary,
        }

    def drive_mount(
        self,
        *,
        account_id: str,
        session: str,
        mount_point: str | None = None,
        force_remount: bool = False,
    ) -> dict[str, Any]:
        """Mount Google Drive at ``/content/drive`` or return interactive Web UI auth guidance."""
        target = (mount_point or "").strip() or DEFAULT_DRIVE_MOUNT_POINT
        raw = self._run_kernel_capture(
            account_id=account_id,
            session=session,
            code=_build_drive_mount_code(target, force_remount),
            timeout_secs=30.0,
        )
        parsed = _extract_marked_json(raw) or {
            "status": "auth_required",
            "mount_point": target,
            "message": "Interactive Google Drive authorization is required in Colab Web UI.",
        }
        status = str(parsed.get("status", "failed"))
        message = str(parsed.get("message", ""))
        auth_url: str | None = None

        url_match = _URL_RE.search(raw)
        if url_match is not None:
            auth_url = url_match.group(0)

        if status == "auth_required" and auth_url is None:
            try:
                auth_url = self._session_service.web_url(account_id, session)["url"]
            except Exception as exc:
                logger.debug("Unable to resolve web_url for Drive auth fallback: %s", exc)

        return {
            "status": status,
            "mount_point": target,
            "message": message,
            "auth_url": auth_url,
        }

    def ssh_connection_info(self, *, account_id: str, session: str) -> dict[str, Any]:
        """Resolve whether local PTY SSH can be spawned for ``(account_id, session)``."""
        ssh_exe = shutil.which("ssh")
        ssh_available = ssh_exe is not None
        pub_key = _find_ssh_public_key(self._ssh_dir)
        has_ssh_key = pub_key is not None
        ssh_key_path = str(pub_key) if pub_key is not None else None

        if not ssh_available:
            return {
                "ssh_available": False,
                "has_ssh_key": has_ssh_key,
                "ssh_key_path": ssh_key_path,
                "can_launch_pty": False,
                "program": None,
                "args": [],
                "fallback_reason": (
                    "OpenSSH client ('ssh') was not found on PATH. "
                    "Using Structured Command Console fallback."
                ),
            }

        if not has_ssh_key:
            return {
                "ssh_available": True,
                "has_ssh_key": False,
                "ssh_key_path": None,
                "can_launch_pty": False,
                "program": None,
                "args": [],
                "fallback_reason": (
                    "No Ed25519/ECDSA SSH key found in ~/.ssh. "
                    "Generate ~/.ssh/id_ed25519 or use Structured Command Console."
                ),
            }

        try:
            profile = self._auth_store.get_profile(account_id)
        except Exception as exc:
            raise RpcHandlerError(RpcErrorCode.NOT_FOUND, str(exc)) from exc

        if not profile.imported_from_default_cli:
            return {
                "ssh_available": True,
                "has_ssh_key": True,
                "ssh_key_path": ssh_key_path,
                "can_launch_pty": False,
                "program": None,
                "args": [],
                "fallback_reason": (
                    "Interactive colab_cli SSH proxy requires a default-CLI imported profile. "
                    "Using Structured Command Console fallback."
                ),
            }

        win = sys.platform == "win32"
        py_exe = sys.executable.replace("\\", "/") if win else sys.executable
        proxy_argv = [
            py_exe,
            "-m",
            "colab_cli.cli",
            "ssh",
            "--proxy-mode",
            "-s",
            session,
        ]
        proxy_cmd = subprocess.list2cmdline(proxy_argv) if win else " ".join(proxy_argv)
        null_dev = "NUL" if win else "/dev/null"
        args = [
            "-o",
            f"ProxyCommand={proxy_cmd}",
            "-o",
            "StrictHostKeyChecking=no",
            "-o",
            f"UserKnownHostsFile={null_dev}",
            "-o",
            "ConnectTimeout=10",
            "-tt",
            "root@colab-runtime",
        ]
        return {
            "ssh_available": True,
            "has_ssh_key": True,
            "ssh_key_path": ssh_key_path,
            "can_launch_pty": True,
            "program": ssh_exe,
            "args": args,
            "fallback_reason": None,
        }

    def ssh_generate_key(self, *, overwrite: bool = False) -> dict[str, Any]:
        """Generate an Ed25519 SSH keypair under ``~/.ssh/id_ed25519`` upon user consent."""
        keygen = shutil.which("ssh-keygen")
        if keygen is None:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                "OpenSSH 'ssh-keygen' executable was not found on PATH.",
            )

        ssh_dir = self._ssh_dir or (Path.home() / ".ssh")
        ssh_dir.mkdir(parents=True, exist_ok=True)
        priv_path = ssh_dir / "id_ed25519"
        pub_path = ssh_dir / "id_ed25519.pub"

        if pub_path.is_file() and not overwrite:
            return {
                "created": False,
                "public_key_path": str(pub_path),
                "message": f"Existing SSH key preserved at {pub_path}",
            }

        if overwrite:
            for p in (priv_path, pub_path):
                if p.exists():
                    p.unlink()

        win = sys.platform == "win32"
        creationflags = getattr(subprocess, "CREATE_NO_WINDOW", 0) if win else 0
        proc = self._subprocess_runner(
            [
                keygen,
                "-t",
                "ed25519",
                "-N",
                "",
                "-C",
                "colab-dashboard",
                "-f",
                str(priv_path),
            ],
            capture_output=True,
            text=True,
            timeout=15,
            creationflags=creationflags,
        )
        if proc.returncode != 0:
            raise RpcHandlerError(
                RpcErrorCode.INTERNAL_ERROR,
                f"ssh-keygen failed: {proc.stderr.strip() or proc.stdout.strip()}",
            )

        return {
            "created": True,
            "public_key_path": str(pub_path),
            "message": f"Generated Ed25519 SSH keypair at {pub_path}",
        }

    def shell_exec_oneshot(
        self,
        *,
        account_id: str,
        session: str,
        command: str,
        timeout_secs: float | None = None,
    ) -> dict[str, Any]:
        """Run a one-shot bash command in ``/content`` as an SSH fallback console."""
        effective_timeout = (
            max(1.0, min(600.0, float(timeout_secs)))
            if timeout_secs is not None
            else DEFAULT_SHELL_TIMEOUT_SECS
        )
        started = time.monotonic()
        raw = self._run_kernel_capture(
            account_id=account_id,
            session=session,
            code=_build_shell_oneshot_code(command, effective_timeout),
            timeout_secs=effective_timeout + 5.0,
        )
        parsed = _extract_marked_json(raw)
        if parsed is None:
            return {
                "stdout": raw,
                "stderr": "",
                "exit_code": 0,
                "duration_ms": int((time.monotonic() - started) * 1000),
            }
        return {
            "stdout": str(parsed.get("stdout", "")),
            "stderr": str(parsed.get("stderr", "")),
            "exit_code": int(parsed.get("exit_code", 0)),
            "duration_ms": int(parsed.get("duration_ms", 0)),
        }
