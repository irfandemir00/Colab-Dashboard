// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Strongly typed Colab GPU/TPU/CPU session and runtime control payloads for
//! JSON-RPC 2.0 communication with the Python sidecar.

use serde::{Deserialize, Serialize};

use crate::accounts::AccountQueryError;

/// Hardware accelerator requested or assigned for a Colab runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum AcceleratorKind {
    /// Standard CPU-only runtime (`NONE` on the Colab wire API).
    Cpu,
    /// NVIDIA Tesla T4 GPU.
    T4,
    /// NVIDIA L4 GPU (high-memory only).
    L4,
    /// NVIDIA G4 GPU.
    G4,
    /// NVIDIA A100 GPU.
    A100,
    /// NVIDIA H100 GPU.
    H100,
    /// Google Cloud TPU v5e-1 (high-memory only).
    V5e1,
    /// Google Cloud TPU v6e-1 (high-memory only).
    V6e1,
}

impl AcceleratorKind {
    /// Ordered list of all selectable runtime hardware options for UI forms.
    pub const ALL: [Self; 8] = [
        Self::Cpu,
        Self::T4,
        Self::L4,
        Self::G4,
        Self::A100,
        Self::H100,
        Self::V5e1,
        Self::V6e1,
    ];

    /// Returns the human-readable badge text shown in session lists and forms.
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::T4 => "T4",
            Self::L4 => "L4",
            Self::G4 => "G4",
            Self::A100 => "A100",
            Self::H100 => "H100",
            Self::V5e1 => "v5e1",
            Self::V6e1 => "v6e1",
        }
    }

    /// Returns `true` when the Colab backend enforces a single high-memory shape
    /// and ignores the explicit `high_mem` flag (`L4`, `v5e1`, `v6e1`).
    pub const fn is_high_mem_only(self) -> bool {
        matches!(self, Self::L4 | Self::V5e1 | Self::V6e1)
    }

    /// Returns `true` for GPU or TPU accelerated runtimes.
    pub const fn is_accelerated(self) -> bool {
        !matches!(self, Self::Cpu)
    }
}

/// Memory shape assigned to a Colab VM instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineShape {
    /// Standard system RAM allocation.
    Standard,
    /// High-RAM system memory allocation (Pro/Pro+ or high-mem-only GPUs/TPUs).
    HighRam,
}

impl MachineShape {
    /// Returns `true` when this VM uses a High-RAM shape.
    pub const fn is_high_ram(self) -> bool {
        matches!(self, Self::HighRam)
    }
}

/// Live execution state of a Colab runtime session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionRuntimeStatus {
    /// Kernel is connected and ready for execution.
    Idle,
    /// Kernel is actively executing code or a command.
    Busy,
    /// Assignment exists on Google servers without a local tracked name yet.
    Orphaned,
}

/// Unified representation of an active Colab runtime across any connected account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Owning account profile UUID.
    pub account_id: String,
    /// Owning account profile display label.
    pub account_label: String,
    /// Owning account email address, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_email: Option<String>,
    /// Friendly local session name (or endpoint prefix for untracked remote VMs).
    pub name: String,
    /// Unique Colab backend runtime endpoint identifier (for example, `m-s-...`).
    pub endpoint: String,
    /// Assigned hardware accelerator type.
    pub accelerator: AcceleratorKind,
    /// Backend variant classification (`DEFAULT`, `GPU`, or `TPU`).
    pub variant: String,
    /// Assigned VM memory shape (`standard` or `high_ram`).
    pub machine_shape: MachineShape,
    /// Current runtime execution status (`idle`, `busy`, or `orphaned`).
    pub status: SessionRuntimeStatus,
    /// Active running task label when `status == Busy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_task: Option<String>,
    /// Runtime proxy base URL used by Jupyter/WebSocket clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_url: Option<String>,
    /// Active Jupyter kernel identifier, if attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_id: Option<String>,
}

/// Request parameters for `sessions.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSessionsParams {
    /// Optional profile identifier to filter sessions to a single account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
}

/// Response payload returned by `sessions.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSessionsResult {
    /// Active sessions aggregated across all queried account profiles.
    pub sessions: Vec<SessionInfo>,
    /// Non-fatal per-account fetch errors so healthy accounts still display.
    #[serde(default)]
    pub errors: Vec<AccountQueryError>,
}

/// Request parameters for `sessions.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSessionParams {
    /// Owning account profile UUID where the VM will be allocated.
    pub account_id: String,
    /// Optional user-chosen session name; sidecar generates a short name if omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Requested hardware accelerator (`CPU`, `T4`, `L4`, `G4`, `A100`, `H100`, `V5E1`, `V6E1`).
    pub accelerator: AcceleratorKind,
    /// Whether to request a High-RAM machine shape when supported.
    #[serde(default)]
    pub high_mem: bool,
}

/// Response payload returned by `sessions.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSessionResult {
    /// Newly allocated and locally tracked Colab session metadata.
    pub session: SessionInfo,
    /// Informational notice when `high_mem` was ignored for a single-shape accelerator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

/// Request parameters for `sessions.stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopSessionParams {
    /// Owning account profile UUID.
    pub account_id: String,
    /// Session name or backend endpoint identifier to terminate.
    pub session: String,
}

/// Response payload returned by `sessions.stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopSessionResult {
    /// Owning account profile UUID.
    pub account_id: String,
    /// Terminated session name or endpoint identifier.
    pub session: String,
    /// Unassigned backend endpoint identifier.
    pub endpoint: String,
}

/// Request parameters for `sessions.stop_all`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopAllSessionsParams {
    /// Optional profile UUID; when `None`, terminates active sessions on all accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
}

/// Response payload returned by `sessions.stop_all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopAllSessionsResult {
    /// Total count of terminated runtime sessions.
    pub stopped_count: u32,
    /// Any per-account or per-session termination errors encountered.
    #[serde(default)]
    pub errors: Vec<AccountQueryError>,
}

/// Request parameters for `sessions.restart_kernel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartKernelParams {
    /// Owning account profile UUID.
    pub account_id: String,
    /// Session name or backend endpoint identifier whose kernel will be restarted.
    pub session: String,
}

/// Response payload returned by `sessions.restart_kernel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartKernelResult {
    /// Owning account profile UUID.
    pub account_id: String,
    /// Session name whose kernel restarted.
    pub session: String,
    /// Updated Jupyter kernel identifier after restart, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_id: Option<String>,
}

/// Request parameters for `sessions.web_url`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebUrlParams {
    /// Owning account profile UUID.
    pub account_id: String,
    /// Session name or backend endpoint identifier.
    pub session: String,
}

/// Response payload returned by `sessions.web_url`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebUrlResult {
    /// Browser URL connecting directly to the existing VM without allocating a new one.
    pub url: String,
}

/// Machine-readable classification stored inside `RpcError::data["kind"]`
/// when runtime allocation fails due to quota, entitlement, or capacity limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaFailureKind {
    /// HTTP 412 / `TooManyAssignmentsError`: account reached active runtime limit.
    TooManyAssignments,
    /// HTTP 400: account lacks entitlement or quota for the selected accelerator.
    AcceleratorQuota,
    /// HTTP 502/503/504: temporary backend capacity shortage or unaccepted Colab ToS.
    CapacityUnavailable,
    /// HTTP 401/403: OAuth token expired or missing required Colab scopes.
    AuthExpired,
    /// Unclassified backend allocation failure.
    Other,
}

/// Structured diagnostic payload deserialized from `RpcError::data` on quota errors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaErrorData {
    /// Machine-readable failure classification for localized UI guidance.
    pub kind: QuotaFailureKind,
    /// Optional HTTP status code returned by the Colab backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    /// Optional accelerator label involved in the rejected request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accelerator: Option<String>,
}
