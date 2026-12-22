<p align="center">
  <img src="assets/brand/colab-dashboard.svg" alt="Colab Dashboard logo" width="96" />
</p>

<h1 align="center">Colab Dashboard</h1>

<p align="center">
  A native, GPU-accelerated desktop studio for <strong>Google Colab</strong> — manage runtimes,
  multiple accounts, notebooks, live telemetry, <code>/content</code> files, PTY/SSH terminals,
  and Python packages from a single local application.
</p>

<p align="center">
  <img alt="Rust 1.85+" src="https://img.shields.io/badge/Rust-1.85%2B-dea584?logo=rust&logoColor=white" />
  <img alt="Python 3.12+" src="https://img.shields.io/badge/Python-3.12%2B-3776AB?logo=python&logoColor=white" />
  <img alt="Platform: Windows" src="https://img.shields.io/badge/Platform-Windows-0078D6?logo=windows&logoColor=white" />
  <img alt="License: MIT" src="https://img.shields.io/badge/License-MIT-green" />
</p>

---

## Overview

Colab Dashboard is built with **Rust + [GPUI](https://github.com/zed-industries/zed)** (`gpui 0.3.0`, `gpui-component 1.1.0`) paired with an automatically managed **Python sidecar** (`google-colab-cli >= 0.8.1`) that communicates over stdio using **JSON-RPC 2.0 NDJSON**.

```text
┌──────────────────────────────┐   JSON-RPC 2.0 / NDJSON (stdio)   ┌────────────────────────────┐
│  Rust desktop shell (GPUI)   │ ────────────────────────────────▶ │  Python sidecar            │
│  crates/colab-app            │                                   │  sidecar/colab_bridge      │
│  crates/colab-core           │ ◀──────────────────────────────── │  google-colab-cli          │
│  crates/colab-protocol       │                                   └─────────────┬──────────────┘
└──────────────────────────────┘                                                 │
                                                                                 ▼
                                                                      Google Colab runtimes
```

## Key Features

- **Multi-Account Management:** Isolated OS keyring credentials and per-profile session stores (`sessions_<profile_id>.json`), one-click default `google-colab-cli` import, browser OAuth2 / ADC onboarding, and live Compute Unit (CCU) balances + hourly burn rates.
- **Sessions & Accelerators:** Unified live runtime list across all connected accounts (`CPU`, `T4`, `L4`, `G4`, `A100`, `H100`, `v5e1`, `v6e1`, `High-RAM`), one-click Launch, Restart Kernel, Stop, Stop All, and **Open in Colab Web UI** (`colab url`) without allocating a new VM.
- **Interactive Notebook Studio:** Standard Jupyter v4 `.ipynb` and `.py` loading/saving (`Ctrl+S`), syntax-highlighted Python cells, Markdown preview, persistent WebSocket kernels, live `stdout`/`stderr`/`tqdm`/ANSI streaming, inline PNG/JPEG plots with zoom & save, `Shift+Enter`, `Ctrl+Enter`, `Run All`, and non-destructive `Interrupt` (SIGINT).
- **Live Telemetry & Cost Guards:** Non-blocking SSH-first (with `IDLE`-kernel fallback) GPU utilization %, VRAM, temperature, RAM, and `/content` disk charts, Idle Auto-Stop countdown, Close Protection dialog, Windows System Tray monitoring, and Windows Toast notifications.
- **Remote `/content` File Explorer & Editor:** Directory browsing, drag-and-drop and picker uploads (files & recursive folders), downloads with transfer progress, confirmed deletion, folder creation, and inline syntax-highlighted editing for `.py`, `.json`, `.yaml`, `.md`, `.txt`, and `.sh` files (`Ctrl+S`).
- **Interactive PTY/SSH Terminal + Fallback Console:** Native local PTY (`portable-pty`) + ANSI/VT100 emulator (`alacritty_terminal`) for full color, `Tab`, `Ctrl+C`, `htop`, and `nvidia-smi -l 1`, user-consented `~/.ssh/id_ed25519` key generation, and automatic fallback to a **Structured Command Console** (`shell.exec_oneshot`) when SSH is unavailable or rate-limited (HTTP 429).
- **Package Manager & Google Drive:** Filterable installed Python package list, one-click `uv pip install --system` (with `pip` fallback), `requirements.txt` installer with live streaming logs, and one-click `/content/drive` Google Drive mount.
- **Flexible Desktop Shell:** Persistent DockArea layout, instant Dark/Light theme switching, instant Turkish/English (`TR`/`EN`) localization, and `Ctrl+K` Command Palette.

---

## Prerequisites

- **Rust** `1.85+` (Edition 2024) with MSVC toolchain on Windows
- **Python** `3.12+` and **`uv`** (recommended)
- **`google-colab-cli >= 0.8.1`** (installed automatically inside `sidecar/.venv` via `uv sync`)
- **OpenSSH Client** (`ssh`, `ssh-keygen`) on `PATH` *(optional — required for interactive PTY/SSH; the app automatically falls back to Structured Command Console if absent)*

---

## Quick Start

### 1. Provision the Python Sidecar

```powershell
uv sync --project sidecar
```

### 2. Run in Development Mode

```powershell
cargo run -p colab-app
```

### 3. Build Optimized Windows Release Binary

```powershell
cargo build --release -p colab-app
```

The release executable is emitted at `target/release/colab-app.exe` with the embedded application icon, PerMonitorV2 DPI + UTF-8 manifest, and version metadata.

---

## Keyboard Shortcuts

| Shortcut | Scope | Action |
| :--- | :--- | :--- |
| `Ctrl+K` / `Cmd+K` | Global | Open Command Palette |
| `Shift+Enter` | Notebook | Run active cell and advance |
| `Ctrl+Enter` / `Cmd+Enter` | Notebook | Run active cell |
| `Ctrl+S` / `Cmd+S` | Notebook / Remote Files | Save active `.ipynb` or remote file |
| `Ctrl+C` | PTY/SSH Terminal | Send SIGINT (`\x03`) to remote shell |

---

## Project Structure

```text
crates/
├── colab-app/        GPUI desktop shell (views, state, tray, commands)
├── colab-core/       Business logic: notebooks, telemetry, guards, sidecar client
└── colab-protocol/   Shared JSON-RPC protocol types (accounts, sessions, files, kernel, telemetry)
sidecar/
├── colab_bridge/     Python JSON-RPC 2.0 stdio sidecar wrapping google-colab-cli
└── tests/            Python sidecar test suite
locales/              TR / EN UI localization strings
assets/brand/         Application icon and brand assets
```

---

## Development

### Verification & Quality Checks

```powershell
# Rust formatting, lints, and tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Python sidecar formatting, lints, and tests
uv run --project sidecar ruff format --check sidecar
uv run --project sidecar ruff check sidecar
uv run --project sidecar pytest sidecar
```

### Troubleshooting

- **Sidecar Disconnected / Missing `google-colab-cli`:** A diagnostic banner appears at the top of the workspace. Run `uv sync --project sidecar` and click **Retry Check**.
- **SSH 429 Rate Limit or Missing Key:** The Terminal panel detects missing `~/.ssh/id_ed25519` keys (offering a one-click generator) and automatically switches to **Structured Command Console** mode if Colab rejects concurrent SSH sessions.

---

## Contributing

Issues and pull requests are welcome. Please run the verification checks above before opening a pull request.

---

## License

MIT License — see [LICENSE](LICENSE) and individual file SPDX headers for copyright notices.
