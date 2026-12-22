# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Non-blocking remote hardware telemetry collector for active Colab VMs.

Collects GPU utilization, VRAM usage, GPU temperature, system RAM, and
``/content`` disk usage periodically (2-5s). Prioritizes an out-of-band SSH
probe so long-running GPU training loops on the Jupyter kernel are never
blocked; automatically falls back to a silent ``IDLE``-only kernel probe when
SSH is unavailable or rate-limited (HTTP 429).
"""

from __future__ import annotations

import logging
import os
import shutil
import subprocess
import sys
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from colab_bridge.auth_store import AuthStore
from colab_bridge.kernel_service import EventEmitter, KernelService
from colab_bridge.protocol import make_notification

logger = logging.getLogger(__name__)

MIN_INTERVAL_SECS: float = 2.0
MAX_INTERVAL_SECS: float = 5.0
DEFAULT_INTERVAL_SECS: float = 3.0
SSH_PROBE_TIMEOUT_SECS: float = 6.0
SSH_FAILURE_COOLDOWN_SECS: float = 30.0
KERNEL_PROBE_TIMEOUT_SECS: float = 5.0

_GPU_MARKER = "__COLAB_GPU__"
_MEM_MARKER = "__COLAB_MEM__"
_DISK_MARKER = "__COLAB_DISK__"

_SSH_COMBINED_CMD = (
    f"echo {_GPU_MARKER}; "
    "nvidia-smi --query-gpu=utilization.gpu,memory.used,memory.total,temperature.gpu,name "
    "--format=csv,noheader,nounits 2>/dev/null || true; "
    f"echo {_MEM_MARKER}; "
    "cat /proc/meminfo 2>/dev/null || true; "
    f"echo {_DISK_MARKER}; "
    "df -B1 /content 2>/dev/null || true"
)

_KERNEL_PROBE_CODE = f"""
import subprocess as _sp
print("{_GPU_MARKER}")
try:
    _r = _sp.run(
        [
            "nvidia-smi",
            "--query-gpu=utilization.gpu,memory.used,memory.total,temperature.gpu,name",
            "--format=csv,noheader,nounits",
        ],
        capture_output=True, text=True, timeout=3
    )
    if _r.returncode == 0 and _r.stdout:
        print(_r.stdout.strip())
except Exception:
    pass
print("{_MEM_MARKER}")
try:
    with open("/proc/meminfo", "r", encoding="utf-8") as _f:
        print(_f.read())
except Exception:
    pass
print("{_DISK_MARKER}")
try:
    _d = _sp.run(["df", "-B1", "/content"], capture_output=True, text=True, timeout=3)
    if _d.returncode == 0 and _d.stdout:
        print(_d.stdout.strip())
except Exception:
    pass
""".strip()

SshProbeCallable = Callable[[str, str], str | None]


def clamp_interval(interval_secs: float | None) -> float:
    """Clamp requested polling cadence into the supported 2.0..=5.0s window."""
    if interval_secs is None:
        return DEFAULT_INTERVAL_SECS
    return max(MIN_INTERVAL_SECS, min(MAX_INTERVAL_SECS, float(interval_secs)))


def _parse_optional_float(token: str) -> float | None:
    """Parse a numeric CSV token, returning ``None`` for ``[N/A]`` or blanks."""
    cleaned = token.strip()
    if not cleaned or cleaned.upper() in ("N/A", "[N/A]", "[NOT SUPPORTED]", "NONE"):
        return None
    try:
        return float(cleaned)
    except ValueError:
        return None


def parse_nvidia_smi_csv(raw: str) -> dict[str, Any]:
    """Parse ``nvidia-smi --format=csv,noheader,nounits`` output into GPU metrics.

    Expects columns: ``utilization.gpu, memory.used, memory.total, temperature.gpu, name``.
    Returns empty dict when no GPU line is present (e.g. CPU-only or TPU VMs).
    """
    for line in raw.splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        parts = [p.strip() for p in stripped.split(",")]
        if len(parts) < 4:
            continue
        gpu_util = _parse_optional_float(parts[0])
        vram_used = _parse_optional_float(parts[1])
        vram_total = _parse_optional_float(parts[2])
        temp_c = _parse_optional_float(parts[3])
        gpu_name = ",".join(parts[4:]).strip() if len(parts) >= 5 else ""

        result: dict[str, Any] = {}
        if gpu_name:
            result["gpu_name"] = gpu_name
        if gpu_util is not None:
            result["gpu_util_pct"] = max(0.0, min(100.0, gpu_util))
        if vram_used is not None:
            result["vram_used_mb"] = max(0.0, vram_used)
        if vram_total is not None:
            result["vram_total_mb"] = max(0.0, vram_total)
        if temp_c is not None:
            result["temp_c"] = temp_c
        return result
    return {}


def parse_proc_meminfo(raw: str) -> tuple[float, float]:
    """Parse Linux ``/proc/meminfo`` text into ``(ram_used_mb, ram_total_mb)``."""
    values_kb: dict[str, float] = {}
    for line in raw.splitlines():
        if ":" not in line:
            continue
        key, rest = line.split(":", 1)
        tokens = rest.strip().split()
        if not tokens:
            continue
        try:
            values_kb[key.strip()] = float(tokens[0])
        except ValueError:
            continue

    total_kb = values_kb.get("MemTotal", 0.0)
    if total_kb <= 0.0:
        return (0.0, 0.0)

    if "MemAvailable" in values_kb:
        avail_kb = values_kb["MemAvailable"]
    else:
        avail_kb = (
            values_kb.get("MemFree", 0.0)
            + values_kb.get("Buffers", 0.0)
            + values_kb.get("Cached", 0.0)
        )

    used_kb = max(0.0, total_kb - max(0.0, avail_kb))
    return (round(used_kb / 1024.0, 2), round(total_kb / 1024.0, 2))


def parse_df_bytes(raw: str) -> tuple[float, float]:
    """Parse ``df -B1 /content`` output into ``(disk_used_gb, disk_total_gb)``."""
    lines = [line.strip() for line in raw.splitlines() if line.strip()]
    if len(lines) < 2:
        return (0.0, 0.0)
    # Handle wrapped lines where filesystem is on line 1 and sizes on line 2.
    tokens = lines[-1].split()
    if len(tokens) < 4:
        return (0.0, 0.0)
    # Standard columns: Filesystem 1B-blocks Used Available Use% Mounted
    # If wrapped, line starts directly with 1B-blocks.
    try:
        if len(tokens) >= 6:
            total_bytes = float(tokens[1])
            used_bytes = float(tokens[2])
        else:
            total_bytes = float(tokens[0])
            used_bytes = float(tokens[1])
    except ValueError:
        return (0.0, 0.0)

    gib = float(1024**3)
    return (round(max(0.0, used_bytes) / gib, 2), round(max(0.0, total_bytes) / gib, 2))


def parse_combined_probe_output(raw: str) -> dict[str, Any] | None:
    """Parse marker-delimited probe output into a partial ``TelemetrySampleEvent`` dict."""
    if _MEM_MARKER not in raw and _DISK_MARKER not in raw and _GPU_MARKER not in raw:
        return None

    sections: dict[str, list[str]] = {
        _GPU_MARKER: [],
        _MEM_MARKER: [],
        _DISK_MARKER: [],
    }
    current: str | None = None
    for line in raw.splitlines():
        stripped = line.strip()
        if stripped in sections:
            current = stripped
            continue
        if current is not None:
            sections[current].append(line)

    gpu_metrics = parse_nvidia_smi_csv("\n".join(sections[_GPU_MARKER]))
    ram_used_mb, ram_total_mb = parse_proc_meminfo("\n".join(sections[_MEM_MARKER]))
    disk_used_gb, disk_total_gb = parse_df_bytes("\n".join(sections[_DISK_MARKER]))

    if ram_total_mb <= 0.0 and disk_total_gb <= 0.0 and not gpu_metrics:
        return None

    sample: dict[str, Any] = {
        "ram_used_mb": ram_used_mb,
        "ram_total_mb": ram_total_mb,
        "disk_used_gb": disk_used_gb,
        "disk_total_gb": disk_total_gb,
    }
    sample.update(gpu_metrics)
    return sample


def _has_usable_ssh_key() -> bool:
    """Return ``True`` when an Ed25519 or ECDSA public key exists under ``~/.ssh``."""
    ssh_dir = Path.home() / ".ssh"
    return (ssh_dir / "id_ed25519.pub").is_file() or (ssh_dir / "id_ecdsa.pub").is_file()


@dataclass
class _Subscription:
    """Active background polling subscription for a single Colab session."""

    account_id: str
    session: str
    interval_secs: float
    stop_event: threading.Event = field(default_factory=threading.Event)
    thread: threading.Thread | None = None
    ssh_cooldown_until: float = 0.0


class TelemetryService:
    """Manages periodic non-blocking hardware telemetry subscriptions."""

    def __init__(
        self,
        auth_store: AuthStore,
        kernel_service: KernelService,
        event_emitter: EventEmitter | None = None,
        ssh_probe: SshProbeCallable | None = None,
        clock: Callable[[], float] | None = None,
    ) -> None:
        """Initialize the telemetry service with injectable transport hooks."""
        self._auth_store = auth_store
        self._kernel_service = kernel_service
        self._event_emitter: EventEmitter = event_emitter or (lambda _frame: None)
        self._ssh_probe: SshProbeCallable = ssh_probe or self._default_ssh_probe
        self._clock: Callable[[], float] = clock or time.monotonic
        self._lock = threading.Lock()
        self._subscriptions: dict[tuple[str, str], _Subscription] = {}

    def subscribe(
        self,
        *,
        account_id: str,
        session: str,
        interval_secs: float | None = None,
    ) -> dict[str, Any]:
        """Start or update periodic telemetry collection for ``(account_id, session)``."""
        effective_interval = clamp_interval(interval_secs)
        key = (account_id, session)

        with self._lock:
            existing = self._subscriptions.get(key)
            if existing is not None:
                existing.interval_secs = effective_interval
                return {
                    "account_id": account_id,
                    "session": session,
                    "interval_secs": effective_interval,
                    "subscribed": True,
                }

            sub = _Subscription(
                account_id=account_id,
                session=session,
                interval_secs=effective_interval,
            )
            worker = threading.Thread(
                target=self._poll_loop,
                args=(sub,),
                name=f"colab-telemetry-{session[:16]}",
                daemon=True,
            )
            sub.thread = worker
            self._subscriptions[key] = sub
            worker.start()

        return {
            "account_id": account_id,
            "session": session,
            "interval_secs": effective_interval,
            "subscribed": True,
        }

    def unsubscribe(
        self,
        *,
        account_id: str | None = None,
        session: str | None = None,
    ) -> dict[str, Any]:
        """Stop matching telemetry subscriptions and return the removed count."""
        removed: list[_Subscription] = []
        with self._lock:
            keys_to_remove = [
                key
                for key in self._subscriptions
                if (account_id is None or key[0] == account_id)
                and (session is None or key[1] == session)
            ]
            for key in keys_to_remove:
                sub = self._subscriptions.pop(key)
                sub.stop_event.set()
                removed.append(sub)

        for sub in removed:
            if sub.thread is not None and sub.thread.is_alive():
                sub.thread.join(timeout=0.5)

        return {"unsubscribed_count": len(removed)}

    def close_all(self) -> None:
        """Stop all active telemetry polling threads during sidecar shutdown."""
        self.unsubscribe()

    def collect_once(self, sub: _Subscription) -> dict[str, Any] | None:
        """Collect a single telemetry sample using SSH-first with IDLE-kernel fallback."""
        now = self._clock()
        raw_output: str | None = None
        source = "ssh"

        if now >= sub.ssh_cooldown_until:
            raw_output = self._ssh_probe(sub.account_id, sub.session)
            if raw_output is None:
                sub.ssh_cooldown_until = now + SSH_FAILURE_COOLDOWN_SECS

        if raw_output is None:
            source = "kernel"
            raw_output = self._kernel_service.execute_silent_if_idle(
                sub.account_id,
                sub.session,
                _KERNEL_PROBE_CODE,
                timeout_secs=KERNEL_PROBE_TIMEOUT_SECS,
            )

        if not raw_output:
            return None

        parsed = parse_combined_probe_output(raw_output)
        if parsed is None:
            return None

        parsed["account_id"] = sub.account_id
        parsed["session"] = sub.session
        parsed["timestamp_ms"] = int(time.time() * 1000)
        parsed["source"] = source
        return parsed

    def _poll_loop(self, sub: _Subscription) -> None:
        """Background daemon loop polling hardware metrics until unsubscribed."""
        while not sub.stop_event.is_set():
            try:
                sample = self.collect_once(sub)
                if sample is not None and not sub.stop_event.is_set():
                    self._emit_sample(sample)
            except Exception as exc:
                logger.debug("Telemetry poll error for '%s': %s", sub.session, exc)
            sub.stop_event.wait(timeout=sub.interval_secs)

    def _emit_sample(self, sample: dict[str, Any]) -> None:
        """Push a ``telemetry_sample`` notification over the sidecar event stream."""
        frame = make_notification(
            "bridge.event",
            {
                "event": "telemetry_sample",
                "data": sample,
            },
        )
        try:
            self._event_emitter(frame)
        except Exception as exc:
            logger.warning("Failed to emit telemetry_sample event: %s", exc)

    def _default_ssh_probe(self, account_id: str, session: str) -> str | None:
        """Run a non-blocking one-shot SSH probe via OpenSSH + ``colab_cli`` proxy."""
        if shutil.which("ssh") is None or not _has_usable_ssh_key():
            return None

        # Only default-CLI imported profiles can be proxied directly via ``colab_cli.cli``.
        try:
            profile = self._auth_store.get_profile(account_id)
        except Exception:
            return None
        if not profile.imported_from_default_cli:
            return None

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
            "--colab-internal-mode",
            "cmd",
        ]
        proxy_cmd = subprocess.list2cmdline(proxy_argv) if win else " ".join(proxy_argv)
        null_dev = "NUL" if win else "/dev/null"

        ssh_cmd = [
            "ssh",
            "-o",
            f"ProxyCommand={proxy_cmd}",
            "-o",
            "StrictHostKeyChecking=no",
            "-o",
            f"UserKnownHostsFile={null_dev}",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=4",
            "-o",
            "LogLevel=ERROR",
            "-T",
            "root@colab-runtime",
            _SSH_COMBINED_CMD,
        ]
        creationflags = getattr(subprocess, "CREATE_NO_WINDOW", 0) if win else 0
        try:
            proc = subprocess.run(
                ssh_cmd,
                capture_output=True,
                text=True,
                timeout=SSH_PROBE_TIMEOUT_SECS,
                env=os.environ.copy(),
                creationflags=creationflags,
            )
            if proc.returncode == 0 and proc.stdout:
                return proc.stdout
        except Exception as exc:
            logger.debug("SSH telemetry probe unavailable for '%s': %s", session, exc)
        return None
