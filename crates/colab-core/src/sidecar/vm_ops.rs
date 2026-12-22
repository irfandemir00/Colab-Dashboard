// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Typed VM operation RPC helpers (packages, Google Drive, SSH info/keygen,
//! and one-shot fallback shell execution) on [`SidecarClient`].

use std::time::Duration;

use colab_protocol::{
    BridgeMethod, DriveMountParams, DriveMountResult, PackagesInstallParams, PackagesInstallResult,
    PackagesListParams, PackagesListResult, ShellExecOneshotParams, ShellExecOneshotResult,
    SshConnectionInfoParams, SshConnectionInfoResult, SshGenerateKeyParams, SshGenerateKeyResult,
};

use super::{REMOTE_ALLOCATION_TIMEOUT, STANDARD_RPC_TIMEOUT, SidecarClient};
use crate::error::CoreError;

/// Generous timeout for remote `uv`/`pip` package installations.
const PACKAGE_INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

impl SidecarClient {
    /// Lists installed Python packages and preferred installer (`uv` or `pip`).
    pub async fn packages_list(
        &self,
        params: &PackagesListParams,
    ) -> Result<PackagesListResult, CoreError> {
        self.call_typed(
            BridgeMethod::PackagesList.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Installs Python packages or `requirements.txt` with live log streaming.
    pub async fn packages_install(
        &self,
        params: &PackagesInstallParams,
    ) -> Result<PackagesInstallResult, CoreError> {
        self.call_typed(
            BridgeMethod::PackagesInstall.as_str(),
            Some(params),
            PACKAGE_INSTALL_TIMEOUT,
        )
        .await
    }

    /// Mounts Google Drive at `/content/drive` on the active Colab runtime.
    pub async fn drive_mount(
        &self,
        params: &DriveMountParams,
    ) -> Result<DriveMountResult, CoreError> {
        self.call_typed(
            BridgeMethod::DriveMount.as_str(),
            Some(params),
            REMOTE_ALLOCATION_TIMEOUT,
        )
        .await
    }

    /// Queries local SSH availability, key presence, and PTY launch arguments.
    pub async fn ssh_connection_info(
        &self,
        params: &SshConnectionInfoParams,
    ) -> Result<SshConnectionInfoResult, CoreError> {
        self.call_typed(
            BridgeMethod::SshConnectionInfo.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Generates an Ed25519 SSH keypair under `~/.ssh/id_ed25519`.
    pub async fn ssh_generate_key(
        &self,
        params: &SshGenerateKeyParams,
    ) -> Result<SshGenerateKeyResult, CoreError> {
        self.call_typed(
            BridgeMethod::SshGenerateKey.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Executes a one-shot bash command via the kernel as an SSH fallback console.
    pub async fn shell_exec_oneshot(
        &self,
        params: &ShellExecOneshotParams,
    ) -> Result<ShellExecOneshotResult, CoreError> {
        self.call_typed(
            BridgeMethod::ShellExecOneshot.as_str(),
            Some(params),
            REMOTE_ALLOCATION_TIMEOUT,
        )
        .await
    }
}
