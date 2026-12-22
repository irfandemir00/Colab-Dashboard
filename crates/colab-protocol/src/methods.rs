// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Strongly typed RPC method identifiers, request/response payloads, and
//! asynchronous sidecar event models.

use serde::{Deserialize, Serialize};

use crate::files::FileTransferProgressEvent;
use crate::kernel::{KernelOutputEvent, KernelStatusEvent};
use crate::telemetry::TelemetrySampleEvent;
use crate::vm_ops::PackageLogEvent;

/// Known JSON-RPC methods exposed by the `colab_bridge` Python sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BridgeMethod {
    /// Health check verifying sidecar liveness and protocol compatibility.
    BridgePing,
    /// Collects environment versions (Python, `google-colab-cli`, SSH client).
    BridgeDiagnostics,
    /// Requests a graceful shutdown of the sidecar main loop.
    BridgeShutdown,
    /// Lists all isolated Google account profiles and default CLI import availability.
    AccountsList,
    /// Imports credentials and sessions from the default `google-colab-cli` installation.
    AccountsImportDefaultCli,
    /// Starts an interactive browser OAuth 2.0 flow for a new isolated profile.
    AccountsStartOAuth,
    /// Exchanges the copied OAuth 2.0 authorization code and saves the profile.
    AccountsCompleteOAuth,
    /// Registers an account profile backed by Application Default Credentials (ADC).
    AccountsAddAdc,
    /// Renames an existing account profile's user-facing display label.
    AccountsUpdateLabel,
    /// Removes an account profile along with its isolated keyring and session state.
    AccountsRemove,
    /// Fetches Compute Unit balance and hourly burn rate for one or all accounts.
    AccountsUsage,
    /// Lists active Colab runtime assignments across one or all accounts.
    SessionsList,
    /// Allocates a new CPU, GPU, or TPU runtime on the selected account.
    SessionsCreate,
    /// Shuts down and unassigns a single Colab runtime.
    SessionsStop,
    /// Shuts down and unassigns all active runtimes for one or all accounts.
    SessionsStopAll,
    /// Restarts the Jupyter kernel inside an existing Colab runtime.
    SessionsRestartKernel,
    /// Generates a direct Colab Web UI reconnect URL for an active runtime.
    SessionsWebUrl,
    /// Attaches to or reuses a persistent remote Jupyter kernel connection.
    KernelAttach,
    /// Executes Python code in a remote kernel with live output streaming.
    KernelExecute,
    /// Interrupts an actively running cell via SIGINT without stopping the VM.
    KernelInterrupt,
    /// Detaches a local WebSocket connection while keeping the remote VM alive.
    KernelDetach,
    /// Starts periodic non-blocking hardware telemetry polling for a session.
    TelemetrySubscribe,
    /// Stops periodic hardware telemetry polling for one or all sessions.
    TelemetryUnsubscribe,
    /// Lists files and subdirectories under a remote path (default `/content`).
    FilesList,
    /// Uploads a local file or directory to the remote Colab VM.
    FilesUpload,
    /// Downloads a remote file from the Colab VM to the local filesystem.
    FilesDownload,
    /// Deletes a remote file or directory on the Colab VM.
    FilesDelete,
    /// Reads a remote UTF-8 text file for in-app editing.
    FilesReadText,
    /// Writes edited UTF-8 text contents back to a remote file.
    FilesWriteText,
    /// Creates a new directory on the remote Colab VM.
    FilesMkdir,
    /// Lists installed Python packages and preferred installer (`uv` or `pip`).
    PackagesList,
    /// Installs Python packages or `requirements.txt` with live log streaming.
    PackagesInstall,
    /// Mounts Google Drive at `/content/drive` on the active Colab VM.
    DriveMount,
    /// Resolves local SSH availability, key presence, and PTY launch arguments.
    SshConnectionInfo,
    /// Generates an Ed25519 SSH keypair under `~/.ssh/id_ed25519` upon user consent.
    SshGenerateKey,
    /// Executes a one-shot bash command via the kernel as an SSH fallback console.
    ShellExecOneshot,
}

impl BridgeMethod {
    /// Returns the canonical dot-namespaced JSON-RPC method string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BridgePing => "bridge.ping",
            Self::BridgeDiagnostics => "bridge.diagnostics",
            Self::BridgeShutdown => "bridge.shutdown",
            Self::AccountsList => "accounts.list",
            Self::AccountsImportDefaultCli => "accounts.import_default_cli",
            Self::AccountsStartOAuth => "accounts.start_oauth",
            Self::AccountsCompleteOAuth => "accounts.complete_oauth",
            Self::AccountsAddAdc => "accounts.add_adc",
            Self::AccountsUpdateLabel => "accounts.update_label",
            Self::AccountsRemove => "accounts.remove",
            Self::AccountsUsage => "accounts.usage",
            Self::SessionsList => "sessions.list",
            Self::SessionsCreate => "sessions.create",
            Self::SessionsStop => "sessions.stop",
            Self::SessionsStopAll => "sessions.stop_all",
            Self::SessionsRestartKernel => "sessions.restart_kernel",
            Self::SessionsWebUrl => "sessions.web_url",
            Self::KernelAttach => "kernel.attach",
            Self::KernelExecute => "kernel.execute",
            Self::KernelInterrupt => "kernel.interrupt",
            Self::KernelDetach => "kernel.detach",
            Self::TelemetrySubscribe => "telemetry.subscribe",
            Self::TelemetryUnsubscribe => "telemetry.unsubscribe",
            Self::FilesList => "files.list",
            Self::FilesUpload => "files.upload",
            Self::FilesDownload => "files.download",
            Self::FilesDelete => "files.delete",
            Self::FilesReadText => "files.read_text",
            Self::FilesWriteText => "files.write_text",
            Self::FilesMkdir => "files.mkdir",
            Self::PackagesList => "packages.list",
            Self::PackagesInstall => "packages.install",
            Self::DriveMount => "drive.mount",
            Self::SshConnectionInfo => "ssh.connection_info",
            Self::SshGenerateKey => "ssh.generate_key",
            Self::ShellExecOneshot => "shell.exec_oneshot",
        }
    }
}

/// Optional payload for `bridge.ping` requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingParams {
    /// Optional client-supplied opaque token echoed back by the sidecar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
}

/// Successful response payload returned by `bridge.ping`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingResult {
    /// Fixed acknowledgement marker (`"pong"`).
    pub status: String,
    /// Sidecar protocol schema version for compatibility verification.
    pub protocol_version: String,
    /// Sidecar process OS identifier (PID) for lifecycle telemetry.
    pub pid: u32,
    /// Echoed client nonce if one was provided in [`PingParams`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
}

/// Successful response payload returned by `bridge.diagnostics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsResult {
    /// Python interpreter version string (for example, `"3.12.10"`).
    pub python_version: String,
    /// Absolute path of the active Python executable running the sidecar.
    pub python_executable: String,
    /// Installed `google-colab-cli` package version, if importable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colab_cli_version: Option<String>,
    /// Indicates whether `colab_cli` modules imported cleanly.
    pub colab_cli_available: bool,
    /// Indicates whether an `ssh` executable was detected on `PATH`.
    pub ssh_available: bool,
    /// Operating system platform identifier reported by Python.
    pub platform: String,
}

/// Severity levels for structured sidecar diagnostic notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidecarLogLevel {
    /// Fine-grained diagnostic event.
    Debug,
    /// Normal operational event.
    Info,
    /// Recoverable anomaly requiring attention.
    Warn,
    /// Failure condition inside a sidecar subsystem.
    Error,
}

/// Typed asynchronous event pushed by the sidecar over JSON-RPC notifications.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum SidecarEvent {
    /// Emitted once the sidecar completes startup initialization.
    Ready {
        /// Sidecar OS process ID.
        pid: u32,
        /// Sidecar protocol version string.
        protocol_version: String,
    },
    /// Structured log entry forwarded from the sidecar runtime.
    Log {
        /// Severity of the log entry.
        level: SidecarLogLevel,
        /// Technical message in English.
        message: String,
    },
    /// Real-time cell output frame emitted during `kernel.execute`.
    KernelOutput(Box<KernelOutputEvent>),
    /// Asynchronous kernel lifecycle status update (`idle`, `busy`, etc.).
    KernelStatus(KernelStatusEvent),
    /// Periodic live hardware telemetry sample (GPU, VRAM, temperature, RAM, disk).
    TelemetrySample(TelemetrySampleEvent),
    /// Live installer output line emitted during `packages.install`.
    PackageLog(PackageLogEvent),
    /// Byte-level transfer progress update emitted during `files.upload` or `files.download`.
    FileTransferProgress(FileTransferProgressEvent),
}
