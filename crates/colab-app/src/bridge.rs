// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Bridges the GPUI desktop UI thread with the Tokio-backed [`SidecarClient`].

use std::sync::{Arc, Mutex};

use colab_core::{CoreError, SidecarClient};
use colab_protocol::{
    AccountListResult, DiagnosticsResult, KernelAttachResult, KernelExecuteParams,
    KernelExecuteResult, KernelInterruptResult, ListSessionsResult, PingResult, QuotaErrorData,
    QuotaFailureKind, RpcErrorCode, TelemetrySubscribeParams, TelemetrySubscribeResult,
    TelemetryUnsubscribeParams, TelemetryUnsubscribeResult, UsageQueryResult,
};
use tokio::runtime::{Handle, Runtime};

mod handle;
mod vm_tools;

pub use vm_tools::{
    call_drive_mount, call_files_delete, call_files_download, call_files_list, call_files_mkdir,
    call_files_read_text, call_files_upload, call_files_write_text, call_packages_install,
    call_packages_list, call_session_web_url, call_shell_exec_oneshot, call_ssh_connection_info,
    call_ssh_generate_key, open_url_in_browser,
};

/// Shared mutex handle owning the lazily started [`BridgeHandle`].
pub type SharedBridge = Arc<Mutex<Option<BridgeHandle>>>;

/// High-level lifecycle state of the local Python `colab_bridge` sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    /// Sidecar startup and initial health probe are in progress.
    Connecting,
    /// Sidecar responded cleanly to `bridge.ping`.
    Connected,
    /// Sidecar failed to start or did not respond to health checks.
    Failed(String),
}

/// Snapshot of the most recent sidecar ping and environment diagnostics.
#[derive(Debug, Clone)]
pub struct BridgeSnapshot {
    /// Current sidecar connection state.
    pub status: ConnectionStatus,
    /// Latest verified ping payload, if connected.
    pub ping: Option<PingResult>,
    /// Measured `bridge.ping` round-trip duration in milliseconds.
    pub latency_ms: Option<u128>,
    /// Latest local environment diagnostics payload, if collected.
    pub diagnostics: Option<DiagnosticsResult>,
}

impl BridgeSnapshot {
    /// Creates an initial connecting snapshot prior to the first probe result.
    pub fn connecting() -> Self {
        Self {
            status: ConnectionStatus::Connecting,
            ping: None,
            latency_ms: None,
            diagnostics: None,
        }
    }
}

/// Structured error surfaced from background sidecar RPC calls to the GPUI layer.
#[derive(Debug, Clone)]
pub struct BridgeCallError {
    /// Human-readable technical error message from the sidecar or transport.
    pub message: String,
    /// Optional structured quota/entitlement classification for localized UI hints.
    pub quota_kind: Option<QuotaFailureKind>,
}

impl BridgeCallError {
    /// Constructs a plain error without quota classification.
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            quota_kind: None,
        }
    }

    /// Converts a [`CoreError`] while preserving structured `QuotaErrorData`.
    pub fn from_core(err: CoreError) -> Self {
        if let CoreError::Rpc { ref error, .. } = err {
            let quota_kind = error
                .data
                .as_ref()
                .and_then(|val| serde_json::from_value::<QuotaErrorData>(val.clone()).ok())
                .map(|parsed| parsed.kind)
                .or_else(|| {
                    if error.code == RpcErrorCode::AUTH_REQUIRED {
                        Some(QuotaFailureKind::AuthExpired)
                    } else {
                        None
                    }
                });
            return Self {
                message: error.message.clone(),
                quota_kind,
            };
        }
        Self::plain(err.to_string())
    }
}

/// Combined state returned by a full accounts + usage + sessions refresh cycle.
#[derive(Debug, Clone)]
pub struct FullSyncPayload {
    /// Registered isolated account profiles and default CLI import availability.
    pub accounts: AccountListResult,
    /// Compute Unit balances and per-account usage errors.
    pub usage: UsageQueryResult,
    /// Active Colab runtime sessions across all profiles.
    pub sessions: ListSessionsResult,
}

/// Owns the dedicated Tokio runtime and live [`SidecarClient`] process handle.
///
/// Dropping this handle runs a deterministic `bridge.shutdown` sequence inside
/// the owned runtime before releasing the child process, ensuring zero orphan
/// Python processes remain after closing the desktop window.
pub struct BridgeHandle {
    runtime: Runtime,
    client: Option<Arc<SidecarClient>>,
}

/// Executes a closure against the lazily initialized [`SharedBridge`] on a background thread.
pub fn with_bridge<T, F>(shared_bridge: &SharedBridge, action: F) -> Result<T, BridgeCallError>
where
    F: FnOnce(&BridgeHandle) -> Result<T, BridgeCallError>,
{
    let mut guard = shared_bridge
        .lock()
        .map_err(|_| BridgeCallError::plain("sidecar lock poisoned"))?;
    if guard.is_none() {
        let handle = BridgeHandle::start().map_err(BridgeCallError::plain)?;
        *guard = Some(handle);
    }
    let Some(handle) = guard.as_ref() else {
        return Err(BridgeCallError::plain("sidecar handle unavailable"));
    };
    action(handle)
}

/// Acquires a lock-free `(Handle, Arc<SidecarClient>)` pair from [`SharedBridge`],
/// lazily starting the sidecar if needed and releasing the mutex immediately.
pub fn acquire_client(
    shared_bridge: &SharedBridge,
) -> Result<(Handle, Arc<SidecarClient>), BridgeCallError> {
    with_bridge(shared_bridge, BridgeHandle::clone_session_handle)
}

/// Attaches to or warms a persistent remote kernel without blocking other RPCs.
pub fn call_kernel_attach(
    shared_bridge: &SharedBridge,
    account_id: String,
    session: String,
) -> Result<KernelAttachResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.kernel_attach(account_id, session).await })
        .map_err(BridgeCallError::from_core)
}

/// Executes Python code on a remote kernel without holding the outer bridge mutex.
pub fn call_kernel_execute(
    shared_bridge: &SharedBridge,
    params: KernelExecuteParams,
) -> Result<KernelExecuteResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.kernel_execute(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Interrupts a running cell immediately even while `kernel.execute` is in flight.
pub fn call_kernel_interrupt(
    shared_bridge: &SharedBridge,
    account_id: String,
    session: String,
) -> Result<KernelInterruptResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.kernel_interrupt(account_id, session).await })
        .map_err(BridgeCallError::from_core)
}

/// Subscribes to periodic non-blocking hardware telemetry for a session.
pub fn call_telemetry_subscribe(
    shared_bridge: &SharedBridge,
    params: TelemetrySubscribeParams,
) -> Result<TelemetrySubscribeResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.telemetry_subscribe(&params).await })
        .map_err(BridgeCallError::from_core)
}

/// Stops periodic hardware telemetry for one or all sessions.
pub fn call_telemetry_unsubscribe(
    shared_bridge: &SharedBridge,
    params: TelemetryUnsubscribeParams,
) -> Result<TelemetryUnsubscribeResult, BridgeCallError> {
    let (rt, client) = acquire_client(shared_bridge)?;
    rt.block_on(async move { client.telemetry_unsubscribe(&params).await })
        .map_err(BridgeCallError::from_core)
}
