// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Typed remote `/content` filesystem RPC helpers on [`SidecarClient`].

use std::time::Duration;

use colab_protocol::{
    BridgeMethod, FilesDeleteParams, FilesDeleteResult, FilesDownloadParams, FilesDownloadResult,
    FilesListParams, FilesListResult, FilesMkdirParams, FilesMkdirResult, FilesReadTextParams,
    FilesReadTextResult, FilesUploadParams, FilesUploadResult, FilesWriteTextParams,
    FilesWriteTextResult,
};

use super::{STANDARD_RPC_TIMEOUT, SidecarClient};
use crate::error::CoreError;

/// Extended timeout for large file or recursive directory transfers.
const FILE_TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);

impl SidecarClient {
    /// Lists files and subdirectories under `params.path` on the remote VM.
    pub async fn files_list(&self, params: &FilesListParams) -> Result<FilesListResult, CoreError> {
        self.call_typed(
            BridgeMethod::FilesList.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Uploads a local file or directory to the remote Colab VM.
    pub async fn files_upload(
        &self,
        params: &FilesUploadParams,
    ) -> Result<FilesUploadResult, CoreError> {
        self.call_typed(
            BridgeMethod::FilesUpload.as_str(),
            Some(params),
            FILE_TRANSFER_TIMEOUT,
        )
        .await
    }

    /// Downloads a remote file from the Colab VM to a local destination path.
    pub async fn files_download(
        &self,
        params: &FilesDownloadParams,
    ) -> Result<FilesDownloadResult, CoreError> {
        self.call_typed(
            BridgeMethod::FilesDownload.as_str(),
            Some(params),
            FILE_TRANSFER_TIMEOUT,
        )
        .await
    }

    /// Deletes a remote file or directory on the Colab VM.
    pub async fn files_delete(
        &self,
        params: &FilesDeleteParams,
    ) -> Result<FilesDeleteResult, CoreError> {
        self.call_typed(
            BridgeMethod::FilesDelete.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Reads a UTF-8 remote text file for inline editing inside the studio.
    pub async fn files_read_text(
        &self,
        params: &FilesReadTextParams,
    ) -> Result<FilesReadTextResult, CoreError> {
        self.call_typed(
            BridgeMethod::FilesReadText.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Saves edited UTF-8 text contents back to a remote file.
    pub async fn files_write_text(
        &self,
        params: &FilesWriteTextParams,
    ) -> Result<FilesWriteTextResult, CoreError> {
        self.call_typed(
            BridgeMethod::FilesWriteText.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Creates a new directory on the remote Colab VM.
    pub async fn files_mkdir(
        &self,
        params: &FilesMkdirParams,
    ) -> Result<FilesMkdirResult, CoreError> {
        self.call_typed(
            BridgeMethod::FilesMkdir.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }
}
