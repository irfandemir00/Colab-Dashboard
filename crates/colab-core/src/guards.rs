// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Cost-protection guards: deterministic Idle Auto-Stop scheduler and
//! threshold-based alert evaluator for VRAM pressure, long cell runs,
//! execution failures, and unexpected session disconnects.

use std::collections::{HashMap, HashSet};

use colab_protocol::{SessionInfo, SessionRuntimeStatus, TelemetrySampleEvent};

/// Default warning lead time before an idle session is automatically stopped.
pub const DEFAULT_IDLE_WARN_LEAD_SECS: u64 = 60;

/// Default idle timeout in minutes when Idle Auto-Stop is enabled globally.
pub const DEFAULT_IDLE_AUTOSTOP_MINUTES: u32 = 30;

/// Default minimum cell runtime (seconds) before emitting a completion toast.
pub const DEFAULT_LONG_CELL_NOTIFY_SECS: u64 = 15;

/// Default VRAM usage percentage threshold triggering a high-VRAM warning.
pub const DEFAULT_VRAM_ALERT_THRESHOLD_PCT: f64 = 95.0;

/// Hysteresis drop threshold (percentage) required to re-arm a VRAM warning.
const VRAM_REARM_HYSTERESIS_PCT: f64 = 85.0;

/// Action emitted by [`IdleAutoStopManager::tick`] when a session reaches its
/// pre-stop warning window or exceeds its idle budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardAction {
    /// Session is within the final warning window (`remaining_secs <= warn_lead_secs`).
    WarnIdleAutoStop {
        /// Owning Google account profile identifier.
        account_id: String,
        /// Friendly session name.
        session: String,
        /// Backend runtime endpoint identifier.
        endpoint: String,
        /// Whole seconds remaining before automatic shutdown triggers.
        remaining_secs: u64,
    },
    /// Session has exceeded its configured idle limit and must be stopped now.
    ExecuteIdleAutoStop {
        /// Owning Google account profile identifier.
        account_id: String,
        /// Friendly session name.
        session: String,
        /// Backend runtime endpoint identifier.
        endpoint: String,
    },
}

#[derive(Debug, Clone)]
struct SessionIdleTracker {
    account_id: String,
    session: String,
    endpoint: String,
    idle_since_ms: Option<u64>,
    warned: bool,
    stop_triggered: bool,
}

/// Deterministic state machine tracking per-session kernel idleness and
/// triggering warning + automatic shutdown actions to prevent Compute Unit waste.
#[derive(Debug, Clone)]
pub struct IdleAutoStopManager {
    /// Whether global Idle Auto-Stop protection is currently active.
    pub enabled: bool,
    /// Global default idle limit in minutes (e.g. 15, 30, or 60).
    pub global_timeout_mins: u32,
    /// Lead time in seconds before auto-stop when a warning notification fires.
    pub warn_lead_secs: u64,
    /// Optional per-session override keyed by `endpoint` (`None` = exempt).
    session_overrides: HashMap<String, Option<u32>>,
    trackers: HashMap<String, SessionIdleTracker>,
}

impl IdleAutoStopManager {
    /// Creates a new manager with explicit initial settings.
    pub fn new(enabled: bool, global_timeout_mins: u32, warn_lead_secs: u64) -> Self {
        Self {
            enabled,
            global_timeout_mins: global_timeout_mins.max(1),
            warn_lead_secs,
            session_overrides: HashMap::new(),
            trackers: HashMap::new(),
        }
    }

    /// Sets a per-session timeout override in minutes, or `None` to exempt this
    /// session from automatic shutdown.
    pub fn set_session_override(&mut self, endpoint: String, timeout_mins: Option<u32>) {
        self.session_overrides
            .insert(endpoint.clone(), timeout_mins.map(|m| m.max(1)));
        if let Some(tracker) = self.trackers.get_mut(&endpoint) {
            tracker.warned = false;
            tracker.stop_triggered = false;
        }
    }

    /// Clears any per-session override so the session follows the global policy.
    pub fn clear_session_override(&mut self, endpoint: &str) {
        self.session_overrides.remove(endpoint);
        if let Some(tracker) = self.trackers.get_mut(endpoint) {
            tracker.warned = false;
            tracker.stop_triggered = false;
        }
    }

    /// Returns the effective idle timeout in minutes for `endpoint`, or `None`
    /// if auto-stop is disabled globally (without an override) or explicitly
    /// exempted for this session.
    pub fn effective_timeout_mins(&self, endpoint: &str) -> Option<u32> {
        if let Some(override_val) = self.session_overrides.get(endpoint) {
            return *override_val;
        }
        if self.enabled {
            Some(self.global_timeout_mins.max(1))
        } else {
            None
        }
    }

    /// Synchronizes tracked sessions against the latest `sessions.list` snapshot.
    ///
    /// Sessions that are `Busy` reset their idle timers; sessions that are `Idle`
    /// begin counting from `now_ms` if not already idle. Terminated sessions are
    /// pruned automatically.
    pub fn sync_sessions(&mut self, sessions: &[SessionInfo], now_ms: u64) {
        let active_endpoints: HashSet<&str> =
            sessions.iter().map(|s| s.endpoint.as_str()).collect();
        self.trackers
            .retain(|ep, _| active_endpoints.contains(ep.as_str()));

        for sess in sessions {
            let is_busy = matches!(sess.status, SessionRuntimeStatus::Busy);
            let entry = self
                .trackers
                .entry(sess.endpoint.clone())
                .or_insert_with(|| SessionIdleTracker {
                    account_id: sess.account_id.clone(),
                    session: sess.name.clone(),
                    endpoint: sess.endpoint.clone(),
                    idle_since_ms: if is_busy { None } else { Some(now_ms) },
                    warned: false,
                    stop_triggered: false,
                });

            entry.account_id.clone_from(&sess.account_id);
            entry.session.clone_from(&sess.name);
            if is_busy {
                entry.idle_since_ms = None;
                entry.warned = false;
                entry.stop_triggered = false;
            } else if entry.idle_since_ms.is_none() {
                entry.idle_since_ms = Some(now_ms);
            }
        }
    }

    /// Updates idle tracking immediately when a `kernel_status` stream event
    /// arrives between periodic `sessions.list` refreshes.
    pub fn mark_kernel_state(&mut self, account_id: &str, session: &str, busy: bool, now_ms: u64) {
        for tracker in self.trackers.values_mut() {
            if tracker.account_id == account_id
                && (tracker.session == session || tracker.endpoint == session)
            {
                if busy {
                    tracker.idle_since_ms = None;
                    tracker.warned = false;
                    tracker.stop_triggered = false;
                } else if tracker.idle_since_ms.is_none() {
                    tracker.idle_since_ms = Some(now_ms);
                }
            }
        }
    }

    /// Evaluates all tracked sessions at `now_ms` and returns any due warning or
    /// auto-stop actions.
    pub fn tick(&mut self, now_ms: u64) -> Vec<GuardAction> {
        let mut actions = Vec::new();
        let warn_lead = self.warn_lead_secs;
        let global_enabled = self.enabled;
        let global_mins = self.global_timeout_mins.max(1);
        let overrides = &self.session_overrides;

        for tracker in self.trackers.values_mut() {
            let timeout_mins = match overrides.get(&tracker.endpoint) {
                Some(override_val) => *override_val,
                None if global_enabled => Some(global_mins),
                None => None,
            };
            let Some(mins) = timeout_mins else {
                continue;
            };
            let Some(idle_since) = tracker.idle_since_ms else {
                continue;
            };

            let elapsed_secs = now_ms.saturating_sub(idle_since) / 1000;
            let limit_secs = u64::from(mins) * 60;

            if elapsed_secs >= limit_secs {
                if !tracker.stop_triggered {
                    tracker.stop_triggered = true;
                    tracker.warned = true;
                    actions.push(GuardAction::ExecuteIdleAutoStop {
                        account_id: tracker.account_id.clone(),
                        session: tracker.session.clone(),
                        endpoint: tracker.endpoint.clone(),
                    });
                }
            } else {
                let remaining = limit_secs - elapsed_secs;
                if remaining <= warn_lead && !tracker.warned {
                    tracker.warned = true;
                    actions.push(GuardAction::WarnIdleAutoStop {
                        account_id: tracker.account_id.clone(),
                        session: tracker.session.clone(),
                        endpoint: tracker.endpoint.clone(),
                        remaining_secs: remaining,
                    });
                }
            }
        }

        actions
    }

    /// Returns the remaining idle seconds before auto-stop for `endpoint`,
    /// or `None` if the session is busy, untracked, or auto-stop is disabled.
    pub fn remaining_secs(&self, endpoint: &str, now_ms: u64) -> Option<u64> {
        let mins = self.effective_timeout_mins(endpoint)?;
        let tracker = self.trackers.get(endpoint)?;
        let idle_since = tracker.idle_since_ms?;
        let elapsed_secs = now_ms.saturating_sub(idle_since) / 1000;
        let limit_secs = u64::from(mins) * 60;
        Some(limit_secs.saturating_sub(elapsed_secs))
    }
}

impl Default for IdleAutoStopManager {
    fn default() -> Self {
        Self::new(
            true,
            DEFAULT_IDLE_AUTOSTOP_MINUTES,
            DEFAULT_IDLE_WARN_LEAD_SECS,
        )
    }
}

/// High-priority desktop alert event eligible for Windows Toast delivery.
#[derive(Debug, Clone, PartialEq)]
pub enum AlertEvent {
    /// GPU VRAM usage crossed the configured high-water threshold (default 95%).
    VramHigh {
        /// Owning Google account profile identifier.
        account_id: String,
        /// Session name or endpoint identifier.
        session: String,
        /// Current VRAM utilization percentage (`0.0..=100.0`).
        vram_pct: f64,
        /// Allocated VRAM in MiB.
        used_mb: f64,
        /// Total VRAM in MiB.
        total_mb: f64,
    },
    /// A long-running notebook cell completed successfully.
    LongCellCompleted {
        /// Session where the cell executed.
        session: String,
        /// Total elapsed duration in whole seconds.
        duration_secs: u64,
    },
    /// A notebook cell terminated with a Python exception or kernel error.
    CellFailed {
        /// Session where the cell executed.
        session: String,
        /// Short exception name and value summary.
        error_summary: String,
    },
    /// An active session's kernel disconnected unexpectedly.
    SessionDisconnected {
        /// Owning Google account profile identifier.
        account_id: String,
        /// Disconnected session name or endpoint identifier.
        session: String,
    },
}

/// Stateful threshold evaluator preventing duplicate alert floods via hysteresis.
#[derive(Debug, Clone)]
pub struct AlertEvaluator {
    /// VRAM utilization percentage at or above which [`AlertEvent::VramHigh`] fires.
    pub vram_threshold_pct: f64,
    /// Minimum cell execution seconds before [`AlertEvent::LongCellCompleted`] fires.
    pub long_cell_secs: u64,
    vram_alerted: HashSet<(String, String)>,
}

impl AlertEvaluator {
    /// Creates an evaluator with explicit VRAM (%) and long-cell (seconds) limits.
    pub fn new(vram_threshold_pct: f64, long_cell_secs: u64) -> Self {
        Self {
            vram_threshold_pct: vram_threshold_pct.clamp(50.0, 100.0),
            long_cell_secs,
            vram_alerted: HashSet::new(),
        }
    }

    /// Evaluates a hardware telemetry sample and emits [`AlertEvent::VramHigh`]
    /// once when VRAM crosses `vram_threshold_pct`, re-arming only after usage
    /// drops below 85% to prevent notification spam.
    pub fn evaluate_telemetry(&mut self, sample: &TelemetrySampleEvent) -> Option<AlertEvent> {
        let pct = sample.vram_usage_pct()?;
        let key = (sample.account_id.clone(), sample.session.clone());

        if pct >= self.vram_threshold_pct {
            if self.vram_alerted.insert(key) {
                return Some(AlertEvent::VramHigh {
                    account_id: sample.account_id.clone(),
                    session: sample.session.clone(),
                    vram_pct: pct,
                    used_mb: sample.vram_used_mb.unwrap_or(0.0),
                    total_mb: sample.vram_total_mb.unwrap_or(0.0),
                });
            }
        } else if pct < VRAM_REARM_HYSTERESIS_PCT {
            self.vram_alerted.remove(&key);
        }
        None
    }

    /// Evaluates a completed notebook cell execution.
    ///
    /// Always emits [`AlertEvent::CellFailed`] when `error_summary` is present;
    /// otherwise emits [`AlertEvent::LongCellCompleted`] when `duration_ms`
    /// exceeds `long_cell_secs * 1000`.
    pub fn evaluate_cell_finished(
        &self,
        session: &str,
        duration_ms: u64,
        error_summary: Option<&str>,
    ) -> Option<AlertEvent> {
        if let Some(err) = error_summary {
            return Some(AlertEvent::CellFailed {
                session: session.to_owned(),
                error_summary: err.to_owned(),
            });
        }
        let duration_secs = duration_ms / 1000;
        if duration_secs >= self.long_cell_secs && self.long_cell_secs > 0 {
            return Some(AlertEvent::LongCellCompleted {
                session: session.to_owned(),
                duration_secs,
            });
        }
        None
    }

    /// Builds a disconnection alert and clears any armed VRAM latch for the session.
    pub fn evaluate_session_disconnected(&mut self, account_id: &str, session: &str) -> AlertEvent {
        self.vram_alerted
            .remove(&(account_id.to_owned(), session.to_owned()));
        AlertEvent::SessionDisconnected {
            account_id: account_id.to_owned(),
            session: session.to_owned(),
        }
    }
}

impl Default for AlertEvaluator {
    fn default() -> Self {
        Self::new(
            DEFAULT_VRAM_ALERT_THRESHOLD_PCT,
            DEFAULT_LONG_CELL_NOTIFY_SECS,
        )
    }
}
