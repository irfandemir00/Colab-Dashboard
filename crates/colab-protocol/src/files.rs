// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Strongly typed remote filesystem RPC payloads for browsing, transferring,
//! and editing files under `/content` on an active Google Colab VM.

use serde::{Deserialize, Serialize};

/// Classification of an entry returned by the Jupyter Contents API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteEntryKind {
    /// Directory containing nested files or subdirectories.
    Directory,
    /// Regular binary or text file.
    File,
    /// Jupyter `.ipynb` notebook document.
    Notebook,
}

impl RemoteEntryKind {
    /// Returns `true` when this entry represents a directory.
    pub const fn is_directory(self) -> bool {
        matches!(self, Self::Directory)
    }
}

/// Metadata describing a single file or directory on the remote Colab VM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFileEntry {
    /// Basename of the file or directory (without leading path segments).
    pub name: String,
    /// Normalized remote path relative to the Jupyter root (for example, `content/train.py`).
    pub path: String,
    /// Strongly typed entry kind (`directory`, `file`, or `notebook`).
    pub kind: RemoteEntryKind,
    /// File size in bytes when reported by the remote server (`None` for directories).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// ISO-8601 last modification timestamp if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    /// Optional MIME type reported by the Jupyter Contents API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mimetype: Option<String>,
}

/// Request parameters for `files.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesListParams {
    /// Isolated account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or backend endpoint identifier.
    pub session: String,
    /// Remote directory path to enumerate (defaults to `/content` server-side when empty).
    pub path: String,
}

/// Response payload returned by `files.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesListResult {
    /// Canonical remote directory path that was listed.
    pub path: String,
    /// Sorted directory entries (directories first, then files alphabetically).
    pub entries: Vec<RemoteFileEntry>,
}

/// Request parameters for `files.upload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesUploadParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Local filesystem path to a file or directory to upload.
    pub local_path: String,
    /// Target remote directory or file path on the Colab VM.
    pub remote_path: String,
    /// Optional client correlation ID for streaming progress notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer_id: Option<String>,
}

/// Response payload returned by `files.upload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesUploadResult {
    /// Canonical remote destination path.
    pub remote_path: String,
    /// Total bytes uploaded across one or more files.
    pub bytes_transferred: u64,
    /// Count of individual files uploaded (greater than 1 for recursive directory uploads).
    pub files_uploaded: u32,
}

/// Request parameters for `files.download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesDownloadParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Remote file path to download from the Colab VM.
    pub remote_path: String,
    /// Destination path on the local host filesystem.
    pub local_path: String,
    /// Optional client correlation ID for streaming progress notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer_id: Option<String>,
}

/// Response payload returned by `files.download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesDownloadResult {
    /// Destination path written on the local host filesystem.
    pub local_path: String,
    /// Total bytes downloaded and written locally.
    pub bytes_transferred: u64,
}

/// Request parameters for `files.delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesDeleteParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Remote file or directory path to delete.
    pub remote_path: String,
}

/// Response payload returned by `files.delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesDeleteResult {
    /// Deleted remote path.
    pub remote_path: String,
    /// Confirms deletion completed on the remote runtime.
    pub deleted: bool,
}

/// Request parameters for `files.read_text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesReadTextParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Remote text file path to read.
    pub remote_path: String,
}

/// Response payload returned by `files.read_text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesReadTextResult {
    /// Remote file path that was read.
    pub remote_path: String,
    /// UTF-8 decoded text contents of the remote file.
    pub content: String,
    /// File size in bytes.
    pub size: u64,
    /// Optional MIME type reported by the remote runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mimetype: Option<String>,
}

/// Request parameters for `files.write_text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesWriteTextParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Remote file path to create or overwrite.
    pub remote_path: String,
    /// UTF-8 text content to persist on the remote VM.
    pub content: String,
}

/// Response payload returned by `files.write_text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesWriteTextResult {
    /// Remote file path that was saved.
    pub remote_path: String,
    /// Number of UTF-8 bytes written.
    pub bytes_written: u64,
}

/// Request parameters for `files.mkdir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesMkdirParams {
    /// Account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or endpoint identifier.
    pub session: String,
    /// Remote directory path to create.
    pub remote_path: String,
}

/// Response payload returned by `files.mkdir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesMkdirResult {
    /// Canonical remote directory path that was created.
    pub remote_path: String,
    /// Indicates the directory now exists on the remote VM.
    pub created: bool,
}

/// Direction of an active remote file transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileTransferDirection {
    /// Uploading from the local machine to the remote Colab VM.
    Upload,
    /// Downloading from the remote Colab VM to the local machine.
    Download,
}

/// Asynchronous progress notification emitted during `files.upload` or `files.download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransferProgressEvent {
    /// Client-supplied or sidecar-generated transfer correlation identifier.
    pub transfer_id: String,
    /// Transfer direction (`upload` or `download`).
    pub direction: FileTransferDirection,
    /// Remote file path currently being transferred.
    pub path: String,
    /// Number of bytes transferred so far.
    pub bytes_done: u64,
    /// Total expected bytes for the transfer (0 if unknown).
    pub bytes_total: u64,
    /// Indicates whether the transfer has finished.
    pub finished: bool,
}
