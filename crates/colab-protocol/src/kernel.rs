// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Strongly typed kernel execution, interruption, and streaming output
//! protocol payloads shared between the Rust desktop client and Python sidecar.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Lifecycle execution state of a remote Colab Jupyter kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KernelExecutionState {
    /// Kernel is starting or establishing its WebSocket channel.
    Starting,
    /// Kernel is connected and ready to execute cells.
    Idle,
    /// Kernel is actively executing a cell.
    Busy,
    /// Kernel connection was closed or lost.
    Disconnected,
}

/// Classification of a single streaming cell output chunk emitted by the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KernelOutputKind {
    /// Standard output stream chunk (`stdout`).
    Stdout,
    /// Standard error stream chunk (`stderr`, including `tqdm` progress bars).
    Stderr,
    /// Rich MIME display bundle (`image/png`, `image/jpeg`, `text/html`, etc.).
    DisplayData,
    /// Final expression evaluation result with optional execution count.
    ExecuteResult,
    /// Structured Python exception with name, value, and ANSI traceback lines.
    Error,
    /// Instruction to clear previously rendered outputs for the active cell.
    ClearOutput,
}

/// Parameters for `kernel.attach` to warm or reuse a persistent kernel connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelAttachParams {
    /// Isolated Google account profile identifier.
    pub account_id: String,
    /// Session name or backend endpoint identifier.
    pub session: String,
}

/// Response returned by `kernel.attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelAttachResult {
    /// Account profile owning the target session.
    pub account_id: String,
    /// Session name or endpoint identifier.
    pub session: String,
    /// Active Jupyter kernel identifier on the remote Colab VM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_id: Option<String>,
    /// Current lifecycle state of the attached kernel.
    pub status: KernelExecutionState,
}

/// Parameters for `kernel.execute` to run a cell with live output streaming.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KernelExecuteParams {
    /// Isolated Google account profile identifier.
    pub account_id: String,
    /// Session name or backend endpoint identifier.
    pub session: String,
    /// Unique client-generated identifier correlating streaming output events.
    pub stream_id: String,
    /// Notebook cell identifier receiving the streamed outputs.
    pub cell_id: String,
    /// Python source code to execute in the remote kernel.
    pub code: String,
    /// Optional idle timeout in seconds (`None` disables the idle timeout).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<f64>,
}

/// Terminal execution status returned once `kernel.execute` completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionReplyStatus {
    /// Cell finished without an unhandled exception.
    Ok,
    /// Cell terminated with a Python exception or interrupt.
    Error,
    /// Cell execution was aborted by the kernel.
    Abort,
}

/// Response returned by `kernel.execute` after the kernel returns to `idle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelExecuteResult {
    /// Correlated execution stream identifier.
    pub stream_id: String,
    /// Target notebook cell identifier.
    pub cell_id: String,
    /// Final execution reply status.
    pub status: ExecutionReplyStatus,
    /// Monotonic kernel execution count assigned to the cell, if reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_count: Option<u32>,
    /// Elapsed wall-clock execution time in milliseconds.
    pub duration_ms: u64,
    /// Exception class name when `status == ExecutionReplyStatus::Error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_name: Option<String>,
    /// Exception message value when `status == ExecutionReplyStatus::Error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_value: Option<String>,
}

/// Parameters for `kernel.interrupt` to send SIGINT without killing the VM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelInterruptParams {
    /// Isolated Google account profile identifier.
    pub account_id: String,
    /// Session name or backend endpoint identifier.
    pub session: String,
}

/// Response returned by `kernel.interrupt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelInterruptResult {
    /// Account profile owning the interrupted session.
    pub account_id: String,
    /// Session name or endpoint identifier.
    pub session: String,
    /// `true` if an interrupt signal was dispatched to the active kernel.
    pub interrupted: bool,
}

/// Parameters for `kernel.detach` to release local WebSocket resources without
/// shutting down the remote Colab VM or kernel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelDetachParams {
    /// Isolated Google account profile identifier.
    pub account_id: String,
    /// Session name or backend endpoint identifier.
    pub session: String,
}

/// Response returned by `kernel.detach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelDetachResult {
    /// Account profile owning the detached session.
    pub account_id: String,
    /// Session name or endpoint identifier.
    pub session: String,
    /// `true` if a pooled runtime connection was active and closed locally.
    pub detached: bool,
}

/// Real-time streaming cell output event pushed by the sidecar during execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KernelOutputEvent {
    /// Stream correlation identifier matching [`KernelExecuteParams::stream_id`].
    pub stream_id: String,
    /// Target notebook cell identifier.
    pub cell_id: String,
    /// Account profile owning the kernel.
    pub account_id: String,
    /// Session name or endpoint identifier.
    pub session: String,
    /// Output event kind determining which optional payload fields are populated.
    pub kind: KernelOutputKind,
    /// Text chunk for `stdout` or `stderr` events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// MIME-keyed data bundle for `display_data` and `execute_result` events.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub data: BTreeMap<String, Value>,
    /// Optional Jupyter metadata associated with a rich display bundle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// Optional execution count for `execute_result` events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_count: Option<u32>,
    /// Exception class name for `error` events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ename: Option<String>,
    /// Exception message value for `error` events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evalue: Option<String>,
    /// ANSI-formatted Python traceback lines for `error` events.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traceback: Vec<String>,
    /// Whether a `clear_output` event requests waiting for the next output frame.
    #[serde(default)]
    pub wait: bool,
}

/// Asynchronous kernel lifecycle status transition pushed by the sidecar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelStatusEvent {
    /// Account profile owning the kernel.
    pub account_id: String,
    /// Session name or endpoint identifier.
    pub session: String,
    /// New execution state of the kernel.
    pub state: KernelExecutionState,
}
