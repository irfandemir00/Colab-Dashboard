// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Strongly typed hardware telemetry subscription and live sample payloads
//! exchanged between the Rust desktop application and the Python sidecar.

use serde::{Deserialize, Serialize};

/// Default polling interval in seconds for live hardware telemetry.
pub const DEFAULT_TELEMETRY_INTERVAL_SECS: f64 = 3.0;

/// Minimum permitted telemetry polling interval in seconds.
pub const MIN_TELEMETRY_INTERVAL_SECS: f64 = 2.0;

/// Maximum permitted telemetry polling interval in seconds.
pub const MAX_TELEMETRY_INTERVAL_SECS: f64 = 5.0;

/// Transport channel used by the sidecar to collect a hardware telemetry sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TelemetrySource {
    /// Collected over an independent SSH probe without touching the Jupyter kernel.
    Ssh,
    /// Collected via a lightweight kernel query only while the kernel is idle.
    Kernel,
}

impl TelemetrySource {
    /// Returns a concise human-readable transport badge label.
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Ssh => "SSH",
            Self::Kernel => "Kernel (IDLE)",
        }
    }
}

/// Request parameters for `telemetry.subscribe` to begin periodic hardware
/// metric collection for a specific active Colab session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySubscribeParams {
    /// Isolated Google account profile identifier owning the target session.
    pub account_id: String,
    /// Active session name or backend endpoint identifier.
    pub session: String,
    /// Requested sampling cadence in seconds (clamped server-side to 2.0..=5.0).
    #[serde(default = "default_interval_secs")]
    pub interval_secs: f64,
}

const fn default_interval_secs() -> f64 {
    DEFAULT_TELEMETRY_INTERVAL_SECS
}

/// Response payload returned by `telemetry.subscribe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySubscribeResult {
    /// Account profile identifier owning the subscribed session.
    pub account_id: String,
    /// Subscribed session name or endpoint identifier.
    pub session: String,
    /// Effective clamped polling interval in seconds.
    pub interval_secs: f64,
    /// Indicates whether the subscription is actively polling.
    pub subscribed: bool,
}

/// Request parameters for `telemetry.unsubscribe`.
///
/// When `account_id` and `session` are both `None`, all active telemetry
/// subscriptions are stopped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryUnsubscribeParams {
    /// Optional account profile identifier to scope unsubscription.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    /// Optional session name or endpoint identifier to unsubscribe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// Response payload returned by `telemetry.unsubscribe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryUnsubscribeResult {
    /// Number of active telemetry subscriptions terminated by this call.
    pub unsubscribed_count: u32,
}

/// Live hardware utilization sample pushed asynchronously by the sidecar via
/// `bridge.event` (`event = "telemetry_sample"`).
///
/// GPU fields are `None` on CPU-only or TPU runtimes where `nvidia-smi` is
/// unavailable, while system RAM and `/content` disk metrics are always
/// populated when the probe succeeds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySampleEvent {
    /// Account profile identifier owning the sampled session.
    pub account_id: String,
    /// Session name or endpoint identifier that produced this sample.
    pub session: String,
    /// Unix epoch timestamp in milliseconds when the sample was captured.
    pub timestamp_ms: u64,
    /// GPU model name reported by `nvidia-smi` (for example, `"Tesla T4"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
    /// GPU compute utilization percentage (`0.0..=100.0`), if a GPU is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_util_pct: Option<f64>,
    /// Allocated GPU video memory in MiB, if a GPU is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_used_mb: Option<f64>,
    /// Total GPU video memory in MiB, if a GPU is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_total_mb: Option<f64>,
    /// GPU core temperature in degrees Celsius, if a GPU is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp_c: Option<f64>,
    /// Used VM system RAM in MiB parsed from `/proc/meminfo`.
    pub ram_used_mb: f64,
    /// Total VM system RAM in MiB parsed from `/proc/meminfo`.
    pub ram_total_mb: f64,
    /// Used disk space on `/content` in GiB parsed from `df -B1 /content`.
    pub disk_used_gb: f64,
    /// Total disk capacity on `/content` in GiB parsed from `df -B1 /content`.
    pub disk_total_gb: f64,
    /// Transport channel that gathered this sample (`ssh` or `kernel`).
    pub source: TelemetrySource,
}

impl TelemetrySampleEvent {
    /// Returns VRAM utilization percentage (`0.0..=100.0`) when both used and
    /// positive total VRAM values are available.
    pub fn vram_usage_pct(&self) -> Option<f64> {
        match (self.vram_used_mb, self.vram_total_mb) {
            (Some(used), Some(total)) if total > 0.0 => {
                Some((used / total * 100.0).clamp(0.0, 100.0))
            }
            _ => None,
        }
    }

    /// Returns system RAM utilization percentage (`0.0..=100.0`), or `0.0` when
    /// `ram_total_mb` is non-positive.
    pub fn ram_usage_pct(&self) -> f64 {
        if self.ram_total_mb <= 0.0 {
            return 0.0;
        }
        (self.ram_used_mb / self.ram_total_mb * 100.0).clamp(0.0, 100.0)
    }

    /// Returns `/content` disk utilization percentage (`0.0..=100.0`), or `0.0`
    /// when `disk_total_gb` is non-positive.
    pub fn disk_usage_pct(&self) -> f64 {
        if self.disk_total_gb <= 0.0 {
            return 0.0;
        }
        (self.disk_used_gb / self.disk_total_gb * 100.0).clamp(0.0, 100.0)
    }
}
