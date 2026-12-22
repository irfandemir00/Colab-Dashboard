// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! JSON-RPC 2.0 envelope types and NDJSON line framing helpers.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ProtocolError, RpcError};

/// Required JSON-RPC specification version string on every wire frame.
pub const JSONRPC_VERSION: &str = "2.0";

/// Maximum permitted size of a single NDJSON line (16 MiB) to protect desktop
/// memory against malformed or unbounded sidecar output.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Monotonic unsigned correlation identifier linking an `RpcRequest` to its
/// corresponding `RpcResponse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestId(pub u64);

/// Outbound JSON-RPC 2.0 request expecting a correlated `RpcResponse`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcRequest {
    /// Protocol version marker; always `"2.0"`.
    pub jsonrpc: String,
    /// Unique request identifier echoed back in the matching response.
    pub id: RequestId,
    /// Dot-namespaced RPC method name (for example, `"bridge.ping"`).
    pub method: String,
    /// Optional structured parameters payload serialized as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl RpcRequest {
    /// Creates a JSON-RPC 2.0 request with typed parameters serialized to JSON.
    ///
    /// Fails with [`ProtocolError::Json`] if `params` cannot be converted into a
    /// `serde_json::Value`.
    pub fn new<T: Serialize>(
        id: RequestId,
        method: impl Into<String>,
        params: Option<&T>,
    ) -> Result<Self, ProtocolError> {
        let encoded_params = match params {
            Some(value) => Some(serde_json::to_value(value)?),
            None => None,
        };
        Ok(Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            id,
            method: method.into(),
            params: encoded_params,
        })
    }
}

/// Inbound JSON-RPC 2.0 response correlated to a previously issued request.
///
/// A valid response carries either `result` or `error`, never both and never
/// neither. Call [`RpcResponse::into_result`] to unwrap into a Rust `Result`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcResponse {
    /// Protocol version marker; must equal `"2.0"`.
    pub jsonrpc: String,
    /// Identifier of the request being answered.
    pub id: RequestId,
    /// Successful return value when `error` is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Structured error payload when `result` is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    /// Validates the envelope invariant and converts the response into a
    /// standard Rust `Result`.
    ///
    /// Returns [`ProtocolError::InvalidResponseEnvelope`] if both `result` and
    /// `error` are present or both are absent.
    pub fn into_result(self) -> Result<Result<Value, RpcError>, ProtocolError> {
        match (self.result, self.error) {
            (Some(value), None) => Ok(Ok(value)),
            (None, Some(err)) => Ok(Err(err)),
            _ => Err(ProtocolError::InvalidResponseEnvelope),
        }
    }
}

/// Asynchronous server-to-client JSON-RPC 2.0 notification (no `id` field).
///
/// Used by the Python sidecar to push streaming kernel outputs, telemetry
/// samples, and lifecycle state transitions without polling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcNotification {
    /// Protocol version marker; must equal `"2.0"`.
    pub jsonrpc: String,
    /// Dot-namespaced notification channel name.
    pub method: String,
    /// Optional structured event payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// Parsed inbound message received from the sidecar `stdout` stream.
#[derive(Debug, Clone, PartialEq)]
pub enum WireMessage {
    /// Correlated response to an outstanding RPC request.
    Response(RpcResponse),
    /// Unsolicited asynchronous event notification from the sidecar.
    Notification(RpcNotification),
}

/// Internal untagged envelope used during decoding to distinguish responses
/// from notifications deterministically by field presence.
#[derive(Deserialize)]
struct RawInboundEnvelope {
    jsonrpc: String,
    id: Option<RequestId>,
    method: Option<String>,
    params: Option<Value>,
    result: Option<Value>,
    error: Option<RpcError>,
}

/// Encodes a serializable JSON-RPC message into a single newline-terminated
/// NDJSON byte frame.
///
/// Rejects frames larger than [`MAX_FRAME_BYTES`] before returning so callers
/// never write oversized lines to the sidecar pipe.
pub fn encode_ndjson_line<T: Serialize>(message: &T) -> Result<String, ProtocolError> {
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    if line.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            actual: line.len(),
            max: MAX_FRAME_BYTES,
        });
    }
    Ok(line)
}

/// Decodes a single NDJSON line from the sidecar into a typed [`WireMessage`].
///
/// Enforces frame size limits, non-empty input, `jsonrpc == "2.0"`, and
/// JSON-RPC response envelope validity (mutually exclusive `result` / `error`).
pub fn decode_ndjson_line(line: &str) -> Result<WireMessage, ProtocolError> {
    if line.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            actual: line.len(),
            max: MAX_FRAME_BYTES,
        });
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(ProtocolError::EmptyFrame);
    }

    let raw: RawInboundEnvelope = serde_json::from_str(trimmed)?;
    if raw.jsonrpc != JSONRPC_VERSION {
        return Err(ProtocolError::UnsupportedVersion { found: raw.jsonrpc });
    }

    if let Some(id) = raw.id {
        let has_result = raw.result.is_some();
        let has_error = raw.error.is_some();
        if has_result == has_error {
            return Err(ProtocolError::InvalidResponseEnvelope);
        }
        return Ok(WireMessage::Response(RpcResponse {
            jsonrpc: raw.jsonrpc,
            id,
            result: raw.result,
            error: raw.error,
        }));
    }

    let Some(method) = raw.method else {
        return Err(ProtocolError::InvalidResponseEnvelope);
    };

    Ok(WireMessage::Notification(RpcNotification {
        jsonrpc: raw.jsonrpc,
        method,
        params: raw.params,
    }))
}
