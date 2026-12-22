// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Error types and structured JSON-RPC 2.0 error codes for sidecar IPC.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Standard JSON-RPC 2.0 and bridge-specific numeric error codes.
///
/// Negative codes in `-32768..=-32000` follow the JSON-RPC 2.0 specification;
/// application-specific sidecar codes occupy `-32099..=-32000`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RpcErrorCode(pub i32);

impl RpcErrorCode {
    /// Invalid JSON payload received by the peer.
    pub const PARSE_ERROR: Self = Self(-32700);
    /// JSON payload does not conform to the JSON-RPC 2.0 schema.
    pub const INVALID_REQUEST: Self = Self(-32600);
    /// Requested method name is unknown to the sidecar dispatcher.
    pub const METHOD_NOT_FOUND: Self = Self(-32601);
    /// Method parameters failed validation or schema deserialization.
    pub const INVALID_PARAMS: Self = Self(-32602);
    /// Unhandled internal failure inside the sidecar handler.
    pub const INTERNAL_ERROR: Self = Self(-32603);
    /// Downstream dependency (such as `google-colab-cli`) is unavailable.
    pub const DEPENDENCY_UNAVAILABLE: Self = Self(-32001);
    /// Sidecar operation exceeded its configured execution timeout.
    pub const OPERATION_TIMEOUT: Self = Self(-32002);
    /// Account credentials are missing, expired, or rejected by Google OAuth.
    pub const AUTH_REQUIRED: Self = Self(-32003);
    /// Colab backend refused runtime allocation due to quota or capacity limits.
    pub const QUOTA_EXCEEDED: Self = Self(-32004);
    /// Requested account profile or Colab session could not be found.
    pub const NOT_FOUND: Self = Self(-32005);
}

/// Structured error object carried inside a failed JSON-RPC 2.0 response.
///
/// Always includes a machine-readable `code` and an English diagnostic
/// `message`; `data` may carry optional structured context for debugging.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    /// Numeric JSON-RPC error code classifying the failure category.
    pub code: RpcErrorCode,
    /// Human-readable technical error summary in English.
    pub message: String,
    /// Optional structured metadata providing additional failure context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl RpcError {
    /// Constructs an `RpcError` without extra structured data.
    pub fn new(code: RpcErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// Constructs an `RpcError` with structured diagnostic metadata.
    pub fn with_data(
        code: RpcErrorCode,
        message: impl Into<String>,
        data: serde_json::Value,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            data: Some(data),
        }
    }
}

/// Errors produced when encoding, framing, or decoding NDJSON IPC messages.
#[derive(Debug, Error)]
pub enum ProtocolError {
    /// Input frame was empty or contained only whitespace.
    #[error("NDJSON frame is empty")]
    EmptyFrame,

    /// Input or output frame exceeded the configured safety size ceiling.
    #[error("NDJSON frame size {actual} bytes exceeds maximum allowed {max} bytes")]
    FrameTooLarge {
        /// Actual byte length of the rejected frame.
        actual: usize,
        /// Maximum permitted byte length.
        max: usize,
    },

    /// JSON payload could not be serialized or deserialized.
    #[error("JSON codec failure: {0}")]
    Json(#[from] serde_json::Error),

    /// Message declared an unsupported `jsonrpc` protocol version string.
    #[error("unsupported jsonrpc version '{found}', expected '2.0'")]
    UnsupportedVersion {
        /// The version value found in the received frame.
        found: String,
    },

    /// Response contained neither `result` nor `error`, or contained both.
    #[error("invalid JSON-RPC response: must include exactly one of 'result' or 'error'")]
    InvalidResponseEnvelope,
}
