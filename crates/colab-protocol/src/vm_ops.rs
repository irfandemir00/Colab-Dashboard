// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Strongly typed VM operations RPC payloads covering Python package
//! management, Google Drive mounting, SSH connection resolution, SSH key
//! generation, and structured one-shot shell fallback execution.

use serde::{Deserialize, Serialize};

/// Package installer backend selected on the remote Colab VM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageInstallerKind {
    /// Fast `uv pip` installer (`uv pip install --system`).
    Uv,
    /// Standard `pip` fallback installer (`python -m pip install`).
    Pip,
}

impl PackageInstallerKind {
    /// Returns a concise display label for UI badges.
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Uv => "uv",
            Self::Pip => "pip",
        }
    }
}

/// Single installed Python package entry reported by `packages.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPackage {
    /// Distribution name (for example, `"torch"`).
    pub name: String,
    /// Installed version string (for example, `"2.6.0+cu124"`).
    pub version: String,
}

/// Request parameters for `packages.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagesListParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
}

/// Response payload returned by `packages.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagesListResult {
    /// Installed Python packages sorted alphabetically by name.
    pub packages: Vec<InstalledPackage>,
    /// Preferred installer detected on the remote VM (`uv` or `pip`).
    pub installer: PackageInstallerKind,
}

/// Request parameters for `packages.install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagesInstallParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Explicit package specifiers (for example, `["polars>=1.0", "einops"]`).
    #[serde(default)]
    pub packages: Vec<String>,
    /// Optional raw `requirements.txt` content to install alongside `packages`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirements_text: Option<String>,
    /// Client correlation identifier used to route live `package_log` events.
    pub stream_id: String,
}

/// Response payload returned by `packages.install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagesInstallResult {
    /// `true` when the installer exited with status code 0.
    pub success: bool,
    /// Installer backend that actually executed the installation (`uv` or `pip`).
    pub installer: PackageInstallerKind,
    /// Process exit code returned by the installer command.
    pub exit_code: i32,
    /// Human-readable summary of the installation outcome.
    pub summary: String,
}

/// Real-time log line emitted by the sidecar during `packages.install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageLogEvent {
    /// Correlation identifier matching [`PackagesInstallParams::stream_id`].
    pub stream_id: String,
    /// Single output line produced by `uv` or `pip`.
    pub line: String,
    /// `true` when the line originated from `stderr`.
    pub is_stderr: bool,
}

/// Outcome classification for a `drive.mount` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveMountStatus {
    /// Google Drive was freshly mounted at the requested mount point.
    Mounted,
    /// Google Drive was already mounted at the requested mount point.
    AlreadyMounted,
    /// Interactive browser/Colab authentication is required to authorize Drive access.
    AuthRequired,
    /// Mount failed due to a runtime or permission error.
    Failed,
}

/// Request parameters for `drive.mount`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveMountParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Target mount point on the remote VM (typically `"/content/drive"`).
    #[serde(default = "default_drive_mount_point")]
    pub mount_point: String,
    /// Whether to pass `force_remount=True` to `google.colab.drive.mount`.
    #[serde(default)]
    pub force_remount: bool,
}

fn default_drive_mount_point() -> String {
    "/content/drive".to_owned()
}

/// Response payload returned by `drive.mount`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveMountResult {
    /// Structured outcome status of the mount attempt.
    pub status: DriveMountStatus,
    /// Target mount point path on the remote VM.
    pub mount_point: String,
    /// Actionable status or guidance message for the user.
    pub message: String,
    /// Optional Colab Web UI or Google auth URL when interactive approval is required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_url: Option<String>,
}

/// Request parameters for `ssh.connection_info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshConnectionInfoParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
}

/// Response payload returned by `ssh.connection_info` describing whether an
/// interactive local PTY SSH session can be spawned or if fallback console mode
/// should be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshConnectionInfoResult {
    /// Whether an OpenSSH `ssh` executable was detected on the host `PATH`.
    pub ssh_available: bool,
    /// Whether a compatible Ed25519 or ECDSA public key exists in `~/.ssh`.
    pub has_ssh_key: bool,
    /// Path to the detected or default SSH public key file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_key_path: Option<String>,
    /// `true` when all prerequisites are met to launch an interactive PTY SSH command.
    pub can_launch_pty: bool,
    /// Executable program path to spawn inside the local PTY (when `can_launch_pty` is `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// Command-line arguments passed to `program` inside the local PTY.
    #[serde(default)]
    pub args: Vec<String>,
    /// Clear explanation when interactive SSH is unavailable and fallback console is recommended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

/// Request parameters for `ssh.generate_key`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshGenerateKeyParams {
    /// When `true`, overwrites an existing `~/.ssh/id_ed25519` keypair.
    #[serde(default)]
    pub overwrite: bool,
}

/// Response payload returned by `ssh.generate_key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshGenerateKeyResult {
    /// `true` when a new Ed25519 keypair was generated (false if an existing key was preserved).
    pub created: bool,
    /// Absolute path to the usable `~/.ssh/id_ed25519.pub` public key.
    pub public_key_path: String,
    /// Concise status summary.
    pub message: String,
}

/// Request parameters for `shell.exec_oneshot` (structured fallback command console).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellExecOneshotParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Shell command string executed inside `/content` via `/bin/bash -lc`.
    pub command: String,
    /// Optional command timeout in seconds (defaults to 60s server-side).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<f64>,
}

/// Response payload returned by `shell.exec_oneshot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellExecOneshotResult {
    /// Captured standard output text (may contain ANSI escape sequences).
    pub stdout: String,
    /// Captured standard error text.
    pub stderr: String,
    /// Process exit code returned by `/bin/bash`.
    pub exit_code: i32,
    /// Total execution wall-clock duration in milliseconds.
    pub duration_ms: u64,
}
