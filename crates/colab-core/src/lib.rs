// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Core non-UI runtime services for Colab Dashboard.

pub mod discovery;
pub mod error;
pub mod guards;
pub mod notebook;
pub mod settings;
pub mod sidecar;
pub mod telemetry;
pub mod terminal;

pub use discovery::{SidecarLaunchConfig, discover_sidecar_config};
pub use error::CoreError;
pub use guards::{
    AlertEvaluator, AlertEvent, DEFAULT_IDLE_AUTOSTOP_MINUTES, DEFAULT_IDLE_WARN_LEAD_SECS,
    DEFAULT_LONG_CELL_NOTIFY_SECS, DEFAULT_VRAM_ALERT_THRESHOLD_PCT, GuardAction,
    IdleAutoStopManager,
};
pub use notebook::{
    AnsiColor, AnsiSegment, CellOutput, CellType, MAX_STREAM_OUTPUT_LINES, NotebookCell,
    NotebookDocument, StreamKind, apply_carriage_returns, decode_base64, load_ipynb_str,
    load_notebook_file, parse_ansi_segments, parse_python_script, save_ipynb_str,
    save_notebook_file, strip_ansi_codes,
};
pub use settings::{AppSettings, LanguageCode, SettingsStore, ThemePreference};
pub use sidecar::SidecarClient;
pub use telemetry::{
    DEFAULT_TELEMETRY_RING_CAPACITY, TelemetryRingBuffer, TelemetryRingIter, TelemetryStore,
    estimated_remaining_hours,
};
pub use terminal::{
    DEFAULT_TERMINAL_COLS, DEFAULT_TERMINAL_ROWS, PtyTerminalSession, TerminalColor,
    TerminalEmulator, TerminalRow, TerminalSnapshot, TerminalSpan,
};
