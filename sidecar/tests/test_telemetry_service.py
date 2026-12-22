# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Unit tests for non-blocking SSH/kernel hardware telemetry collection."""

from __future__ import annotations

import json
import subprocess
import threading
from dataclasses import dataclass
from pathlib import Path
from typing import Any
from unittest.mock import Mock

import pytest

from colab_bridge.auth_store import AuthStore
from colab_bridge.dispatcher import BridgeDispatcher
from colab_bridge.kernel_service import KernelService
from colab_bridge.ssh_proxy import proxy_command
from colab_bridge.telemetry_service import (
    TelemetryService,
    _Subscription,
    clamp_interval,
    parse_combined_probe_output,
    parse_df_bytes,
    parse_nvidia_smi_csv,
    parse_proc_meminfo,
)

SAMPLE_PROBE_GPU = """__COLAB_GPU__
84, 14592, 15360, 71, Tesla T4
__COLAB_MEM__
MemTotal:       13290460 kB
MemFree:         2048000 kB
MemAvailable:    6645230 kB
__COLAB_DISK__
Filesystem     1B-blocks        Used   Available Use% Mounted on
overlay      115658190848 37044092928 78614097920  33% /content
"""

SAMPLE_PROBE_CPU_ONLY = """__COLAB_GPU__
__COLAB_MEM__
MemTotal:        8388608 kB
MemFree:         2097152 kB
Buffers:          524288 kB
Cached:          1572864 kB
__COLAB_DISK__
Filesystem     1B-blocks        Used   Available Use% Mounted on
overlay      53687091200 10737418240 42949672960  20% /content
"""


@dataclass
class _FakeSessionRecord:
    name: str
    endpoint: str
    url: str = "https://fake.runtime"
    token: str = "tok"
    kernel_id: str | None = "k-1"
    session_id: str | None = "s-1"


class _FakeStateStore:
    def __init__(self, record: _FakeSessionRecord) -> None:
        self._record = record

    def get(self, name: str) -> _FakeSessionRecord | None:
        return self._record if name == self._record.name else None

    def add(self, record: _FakeSessionRecord) -> None:
        self._record = record


class _FakeRuntime:
    def __init__(self, stdout_reply: str) -> None:
        self.kernel_client = object()
        self.kernel_id = "k-1"
        self._stdout_reply = stdout_reply
        self.probe_calls = 0

    def _execute_streaming(self, _code: str, hook: Any, _timeout: Any) -> dict[str, Any]:
        self.probe_calls += 1
        hook(
            {
                "header": {"msg_type": "stream"},
                "content": {"name": "stdout", "text": self._stdout_reply},
            }
        )
        return {"content": {"status": "ok", "execution_count": 1}}

    def stop(self, shutdown_kernel: bool = False) -> None:
        _ = shutdown_kernel


def test_parsers_handle_gpu_cpu_and_edge_cases() -> None:
    """Verify nvidia-smi, /proc/meminfo, and df -B1 parsers across normal and edge inputs."""
    gpu = parse_nvidia_smi_csv("84, 14592, 15360, 71, Tesla T4\n")
    assert gpu["gpu_util_pct"] == 84.0
    assert gpu["vram_used_mb"] == 14592.0
    assert gpu["vram_total_mb"] == 15360.0
    assert gpu["temp_c"] == 71.0
    assert gpu["gpu_name"] == "Tesla T4"

    na_gpu = parse_nvidia_smi_csv("[N/A], 512, 16384, [Not Supported], L4\n")
    assert "gpu_util_pct" not in na_gpu
    assert "temp_c" not in na_gpu
    assert na_gpu["vram_used_mb"] == 512.0
    assert na_gpu["gpu_name"] == "L4"

    assert parse_nvidia_smi_csv("") == {}

    ram_used, ram_total = parse_proc_meminfo("MemTotal: 10485760 kB\nMemAvailable: 2621440 kB\n")
    assert ram_total == 10240.0
    assert ram_used == 7680.0
    assert parse_proc_meminfo("invalid") == (0.0, 0.0)

    disk_used, disk_total = parse_df_bytes(
        "Filesystem 1B-blocks Used Available Use% Mounted\n"
        "overlay 107374182400 21474836480 85899345920 20% /content\n"
    )
    assert disk_total == 100.0
    assert disk_used == 20.0
    assert parse_df_bytes("header only") == (0.0, 0.0)

    combined = parse_combined_probe_output(SAMPLE_PROBE_CPU_ONLY)
    assert combined is not None
    assert "gpu_util_pct" not in combined
    assert combined["ram_total_mb"] == 8192.0
    assert combined["ram_used_mb"] == 4096.0
    assert combined["disk_total_gb"] == 50.0
    assert combined["disk_used_gb"] == 10.0

    assert clamp_interval(0.5) == 2.0
    assert clamp_interval(12.0) == 5.0
    assert clamp_interval(None) == 3.0


def test_ssh_telemetry_continues_while_kernel_is_busy(tmp_path: Any) -> None:
    """SSH probe must collect metrics even while the Jupyter kernel lock is held."""
    auth_store = AuthStore(state_dir=tmp_path)
    fake_rt = _FakeRuntime(SAMPLE_PROBE_GPU)
    kernel_svc = KernelService(
        auth_store,
        runtime_factory=lambda **_kw: fake_rt,
        state_store_factory=lambda _aid: _FakeStateStore(_FakeSessionRecord("train-t4", "ep-1")),
    )
    kernel_svc.attach("acct-1", "train-t4")

    # Simulate an active GPU training loop holding the kernel execution lock.
    pooled = kernel_svc._pool[("acct-1", "train-t4")]
    assert pooled.exec_lock.acquire(blocking=False)
    try:
        assert kernel_svc.is_busy("acct-1", "train-t4") is True
        telemetry_svc = TelemetryService(
            auth_store,
            kernel_svc,
            ssh_probe=lambda _aid, _sess: SAMPLE_PROBE_GPU,
        )
        sub = _Subscription(account_id="acct-1", session="train-t4", interval_secs=2.0)
        sample = telemetry_svc.collect_once(sub)
        assert sample is not None
        assert sample["source"] == "ssh"
        assert sample["gpu_util_pct"] == 84.0
        assert sample["vram_used_mb"] == 14592.0
        assert fake_rt.probe_calls == 0
    finally:
        pooled.exec_lock.release()


def test_ssh_probe_uses_dashboard_profile(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    auth = AuthStore(state_dir=tmp_path)
    auth._save_profiles([{"id": "acct-1", "imported_from_default_cli": False}])
    service = TelemetryService(auth, KernelService(auth))
    monkeypatch.setattr("shutil.which", lambda _: "ssh")
    monkeypatch.setattr("colab_bridge.telemetry_service._has_usable_ssh_key", lambda: True)
    run = Mock(return_value=subprocess.CompletedProcess([], 0, stdout=SAMPLE_PROBE_GPU))
    monkeypatch.setattr(subprocess, "run", run)
    sub = _Subscription(account_id="acct-1", session="train-t4", interval_secs=2.0)
    sample = service.collect_once(sub)
    assert sample is not None and sample["source"] == "ssh"
    assert sample["gpu_name"] == "Tesla T4"
    assert "ProxyCommand=" + proxy_command("acct-1", "train-t4", "cmd") in run.call_args.args[0]


def test_fallback_skips_when_busy_and_collects_when_idle(tmp_path: Any) -> None:
    """When SSH fails, fallback must never block a busy kernel and must work when idle."""
    auth_store = AuthStore(state_dir=tmp_path)
    fake_rt = _FakeRuntime(SAMPLE_PROBE_GPU)
    kernel_svc = KernelService(
        auth_store,
        runtime_factory=lambda **_kw: fake_rt,
        state_store_factory=lambda _aid: _FakeStateStore(_FakeSessionRecord("train-t4", "ep-1")),
    )
    kernel_svc.attach("acct-1", "train-t4")

    ssh_attempts = 0

    def _failing_ssh(_aid: str, _sess: str) -> str | None:
        nonlocal ssh_attempts
        ssh_attempts += 1
        raise OSError("SSH unavailable")

    now = [100.0]
    telemetry_svc = TelemetryService(
        auth_store,
        kernel_svc,
        ssh_probe=_failing_ssh,
        clock=lambda: now[0],
    )
    sub = _Subscription(account_id="acct-1", session="train-t4", interval_secs=2.0)

    # While kernel is busy, SSH fails and kernel fallback skips cleanly.
    pooled = kernel_svc._pool[("acct-1", "train-t4")]
    assert pooled.exec_lock.acquire(blocking=False)
    try:
        assert telemetry_svc.collect_once(sub) is None
        assert ssh_attempts == 1
        assert fake_rt.probe_calls == 0
    finally:
        pooled.exec_lock.release()

    # Once kernel is idle, SSH is still in cooldown so kernel fallback runs directly.
    now[0] = 105.0
    sample = telemetry_svc.collect_once(sub)
    assert sample is not None
    assert sample["source"] == "kernel"
    assert sample["gpu_name"] == "Tesla T4"
    assert ssh_attempts == 1
    assert fake_rt.probe_calls == 1


def test_dispatcher_telemetry_subscribe_emits_samples_and_cleans_up(tmp_path: Any) -> None:
    """End-to-end dispatcher test for telemetry.subscribe, live events, and unsubscribe."""
    received: list[dict[str, Any]] = []
    got_sample = threading.Event()

    def _emitter(frame: dict[str, Any]) -> None:
        received.append(frame)
        params = frame.get("params", {})
        if params.get("event") == "telemetry_sample":
            got_sample.set()

    auth_store = AuthStore(state_dir=tmp_path)
    kernel_svc = KernelService(auth_store, event_emitter=_emitter)
    telemetry_svc = TelemetryService(
        auth_store,
        kernel_svc,
        event_emitter=_emitter,
        ssh_probe=lambda _aid, _sess: SAMPLE_PROBE_GPU,
    )
    dispatcher = BridgeDispatcher(
        auth_store=auth_store,
        kernel_service=kernel_svc,
        telemetry_service=telemetry_svc,
        event_emitter=_emitter,
    )

    sub_resp = dispatcher.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 10,
                "method": "telemetry.subscribe",
                "params": {"account_id": "acct-1", "session": "train-t4", "interval_secs": 2.0},
            }
        )
    )
    assert sub_resp is not None
    assert sub_resp["result"]["subscribed"] is True
    assert got_sample.wait(timeout=2.0)

    sample_events = [
        f["params"]["data"]
        for f in received
        if f.get("method") == "bridge.event"
        and f.get("params", {}).get("event") == "telemetry_sample"
    ]
    assert len(sample_events) >= 1
    assert sample_events[0]["gpu_name"] == "Tesla T4"
    assert sample_events[0]["source"] == "ssh"

    unsub_resp = dispatcher.handle_line(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 11,
                "method": "telemetry.unsubscribe",
                "params": {"account_id": "acct-1", "session": "train-t4"},
            }
        )
    )
    assert unsub_resp is not None
    assert unsub_resp["result"]["unsubscribed_count"] == 1
