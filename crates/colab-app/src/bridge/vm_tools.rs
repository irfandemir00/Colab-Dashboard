// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Lock-free background bridge helpers for remote VM tools:
//! filesystem CRUD, Python package manager, Google Drive mount, SSH
//! connection resolution/keygen, fallback shell execution, and Colab Web URL.

use colab_protocol::{
    DriveMountParams, DriveMountResult, FilesDeleteParams, FilesDeleteResult, FilesDownloadParams,
    FilesDownloadResult, FilesListParams, FilesListResult, FilesMkdirParams, FilesMkdirResult,
    FilesReadTextParams, FilesReadTextResult, FilesUploadParams, FilesUploadResult,
    FilesWriteTextParams, FilesWriteTextResult, PackagesInstallParams, PackagesInstallResult,
    PackagesListParams, PackagesListResult, ShellExecOneshotParams, ShellExecOneshotResult,
    SshConnectionInfoParams, SshConnectionInfoResult, SshGenerateKeyParams, SshGenerateKeyResult,
    WebUrlResult,
};

use super::{BridgeCallError, SharedBridge, acquire_client};

/// Lists entries inside a remote `/content` directory.
pub fn call_files_list(
    shared_bridge: &SharedBridge,
    params: FilesListParams,
) -> Result<FilesListResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.files_list(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Uploads a local file or directory to the remote Colab VM.
pub fn call_files_upload(
    shared_bridge: &SharedBridge,
    params: FilesUploadParams,
) -> Result<FilesUploadResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.files_upload(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Downloads a remote file from the Colab VM to a local path.
pub fn call_files_download(
    shared_bridge: &SharedBridge,
    params: FilesDownloadParams,
) -> Result<FilesDownloadResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.files_download(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Deletes a remote file or directory on the Colab VM.
pub fn call_files_delete(
    shared_bridge: &SharedBridge,
    params: FilesDeleteParams,
) -> Result<FilesDeleteResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.files_delete(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Reads a UTF-8 remote text file for inline editing.
pub fn call_files_read_text(
    shared_bridge: &SharedBridge,
    params: FilesReadTextParams,
) -> Result<FilesReadTextResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.files_read_text(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Writes edited UTF-8 text back to a remote file.
pub fn call_files_write_text(
    shared_bridge: &SharedBridge,
    params: FilesWriteTextParams,
) -> Result<FilesWriteTextResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.files_write_text(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Creates a new directory on the remote Colab VM.
pub fn call_files_mkdir(
    shared_bridge: &SharedBridge,
    params: FilesMkdirParams,
) -> Result<FilesMkdirResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.files_mkdir(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Lists installed Python packages and preferred installer on the remote VM.
pub fn call_packages_list(
    shared_bridge: &SharedBridge,
    params: PackagesListParams,
) -> Result<PackagesListResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.packages_list(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Installs Python packages or `requirements.txt` with live log streaming.
pub fn call_packages_install(
    shared_bridge: &SharedBridge,
    params: PackagesInstallParams,
) -> Result<PackagesInstallResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.packages_install(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Mounts Google Drive at `/content/drive` on the active Colab VM.
pub fn call_drive_mount(
    shared_bridge: &SharedBridge,
    params: DriveMountParams,
) -> Result<DriveMountResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.drive_mount(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Resolves SSH availability, key presence, and PTY launch parameters.
pub fn call_ssh_connection_info(
    shared_bridge: &SharedBridge,
    params: SshConnectionInfoParams,
) -> Result<SshConnectionInfoResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.ssh_connection_info(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Generates an Ed25519 SSH keypair under `~/.ssh/id_ed25519`.
pub fn call_ssh_generate_key(
    shared_bridge: &SharedBridge,
    params: SshGenerateKeyParams,
) -> Result<SshGenerateKeyResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.ssh_generate_key(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Executes a one-shot bash command via the kernel as an SSH fallback console.
pub fn call_shell_exec_oneshot(
    shared_bridge: &SharedBridge,
    params: ShellExecOneshotParams,
) -> Result<ShellExecOneshotResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.shell_exec_oneshot(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Fetches the direct Google Colab Web UI reconnect URL for an active session.
pub fn call_session_web_url(
    shared_bridge: &SharedBridge,
    account_id: String,
    session: String,
) -> Result<WebUrlResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.session_web_url(account_id, session).await })
        .map_err(BridgeCallError::from_core)
}

/// Opens an `https://` URL in the user's default system web browser.
pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("Refusing to open non-HTTP(S) URL".to_owned());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|err| format!("failed to launch default browser: {err}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|err| format!("failed to launch default browser: {err}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|err| format!("failed to launch default browser: {err}"))?;
        Ok(())
    }
}
