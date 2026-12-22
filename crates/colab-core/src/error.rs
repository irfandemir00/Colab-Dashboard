// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Error taxonomy for `colab-core` sidecar lifecycle and IPC operations.

use std::path::PathBuf;
use std::time::Duration;

use colab_protocol::{ProtocolError, RpcError};
use thiserror::Error;

/// Unified error type returned by `colab-core` runtime services.
#[derive(Debug, Error)]
pub enum CoreError {
    /// Failed to locate the `sidecar` Python package directory on disk.
    #[error("unable to locate colab_bridge sidecar directory starting from '{searched_from}'")]
    SidecarNotFound {
        /// Base directory from which upward discovery started.
        searched_from: PathBuf,
    },

    /// Spawning the Python sidecar OS process failed.
    #[error("failed to spawn sidecar executable '{program}': {source}")]
    SpawnFailed {
        /// Executable path or command attempted.
        program: String,
        /// Underlying OS I/O error.
        #[source]
        source: std::io::Error,
    },

    /// Standard input/output pipe was unavailable after spawning the child.
    #[error("sidecar stdio pipe '{pipe}' was unexpectedly missing")]
    MissingStdioPipe {
        /// Name of the missing pipe (`stdin`, `stdout`, or `stderr`).
        pipe: &'static str,
    },

    /// Writing to or reading from the sidecar pipe failed.
    #[error("sidecar I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Framing or JSON-RPC codec violation on the wire.
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),

    /// Response JSON could not be deserialized into the expected typed payload.
    #[error("failed to deserialize RPC result for '{method}': {source}")]
    ResultDeserialization {
        /// RPC method name whose payload failed deserialization.
        method: String,
        /// Underlying JSON error.
        #[source]
        source: serde_json::Error,
    },

    /// Sidecar returned a structured JSON-RPC 2.0 error object.
    #[error("RPC method '{method}' failed (code {}): {}", error.code.0, error.message)]
    Rpc {
        /// RPC method name that produced the error.
        method: String,
        /// Boxed structured JSON-RPC error details to keep `CoreError` compact.
        error: Box<RpcError>,
    },

    /// An RPC call did not receive a reply before its deadline expired.
    #[error("RPC method '{method}' timed out after {timeout:?}")]
    Timeout {
        /// RPC method name that exceeded the deadline.
        method: String,
        /// Configured timeout duration.
        timeout: Duration,
    },

    /// Sidecar process exited or closed its pipes while an operation was pending.
    #[error("sidecar connection closed unexpectedly")]
    SidecarClosed,

    /// Base64 MIME payload could not be decoded cleanly.
    #[error("invalid base64 payload: {reason}")]
    InvalidBase64 {
        /// Diagnostic description of the malformed base64 input.
        reason: String,
    },

    /// Notebook `.ipynb` file is malformed or uses an unsupported schema version.
    #[error("notebook format error: {reason}")]
    NotebookFormat {
        /// Diagnostic description of the format mismatch.
        reason: String,
    },
}
