// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Central reactive application state coordinating sidecar RPC actions,
//! multi-account balances, active sessions, localization, and persistent settings.
//!
//! The struct definition and synchronous preference/activity helpers live in
//! this module; asynchronous sidecar workflows are grouped by domain in the
//! `sync`, `accounts`, and `sessions` submodules and share the
//! `run_bridge_action` lifecycle helper defined below.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use colab_core::{
    AlertEvaluator, AppSettings, DEFAULT_IDLE_WARN_LEAD_SECS, IdleAutoStopManager, LanguageCode,
    SettingsStore, TelemetryStore, ThemePreference,
};
use colab_protocol::{
    AccountProfile, AccountUsage, QuotaFailureKind, SessionInfo, StartOAuthResult,
};
use gpui::{Context, Window};
use gpui_component::{Theme, ThemeMode};
use serde_json::Value;
use tracing::warn;

use crate::bridge::{BridgeCallError, BridgeHandle, BridgeSnapshot, SharedBridge, with_bridge};
use crate::i18n::I18nCatalog;
use crate::tray::TrayService;

mod accounts;
mod sessions;
mod sync;
pub(crate) mod telemetry;

/// Maximum number of activity log entries retained in memory.
const MAX_ACTIVITY_ENTRIES: usize = 200;

/// Visual severity for activity log entries and transient status banners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
    /// Informational operational event.
    Info,
    /// Successful completion of a user action.
    Success,
    /// Non-fatal warning or partial account error.
    Warning,
    /// Action or RPC failure requiring attention.
    Error,
}

/// Single entry displayed in the bottom Activity & Logs drawer.
#[derive(Debug, Clone)]
pub struct ActivityEntry {
    /// Local event time, with explicit UTC fallback.
    pub time: String,
    /// Severity badge classification.
    pub level: NoticeLevel,
    /// Concise message rendered in the activity list.
    pub message: String,
}

/// Transient top-level feedback banner displayed inside the workspace.
#[derive(Debug, Clone)]
pub struct BannerNotice {
    /// Each replacement gets its own display interval.
    pub created_ms: u64,
    /// Visual tone (`Info`, `Success`, `Warning`, or `Error`).
    pub level: NoticeLevel,
    /// Localized or technical message shown to the user.
    pub message: String,
}

impl BannerNotice {
    pub(crate) fn new(level: NoticeLevel, message: String) -> Self {
        Self {
            created_ms: telemetry::now_epoch_ms(),
            level,
            message,
        }
    }

    fn expired(&self, now_ms: u64) -> bool {
        let lifetime = match self.level {
            NoticeLevel::Info | NoticeLevel::Success => 4_000,
            NoticeLevel::Warning | NoticeLevel::Error => 8_000,
        };
        now_ms.saturating_sub(self.created_ms) >= lifetime
    }
}

/// Reactive state entity shared across all dock panels, modals, and the command palette.
pub struct AppState {
    /// Lazily started sidecar bridge shared with background tasks.
    pub bridge: SharedBridge,
    settings_store: SettingsStore,
    /// Persisted user settings (theme, language, dock layout).
    pub settings: AppSettings,
    /// Embedded Turkish/English localization catalog.
    pub i18n: I18nCatalog,
    /// Latest sidecar ping and local environment diagnostics.
    pub snapshot: BridgeSnapshot,
    /// Registered isolated Google account profiles.
    pub accounts: Vec<AccountProfile>,
    /// Whether default `google-colab-cli` credentials can be imported.
    pub default_cli_available: bool,
    /// Latest Compute Unit usage indexed by `account_id`.
    pub usages: HashMap<String, AccountUsage>,
    /// Per-account usage error notes indexed by `account_id`.
    pub usage_errors: HashMap<String, String>,
    /// Active Colab runtime sessions aggregated across all connected accounts.
    pub sessions: Vec<SessionInfo>,
    /// Currently selected session endpoint for the right-hand Inspector panel.
    pub selected_session_endpoint: Option<String>,
    /// Currently selected account profile identifier.
    pub selected_account_id: Option<String>,
    /// Indicates an in-flight sidecar health probe or full sync.
    pub refreshing: bool,
    /// Indicates an in-flight mutating action (create/stop/restart/auth).
    pub busy_action: bool,
    /// Active pending OAuth 2.0 flow initiated from the Add Account modal.
    pub pending_oauth: Option<StartOAuthResult>,
    /// Latest error specifically from the active modal flow (e.g., quota error).
    pub modal_error: Option<String>,
    /// Transient workspace-wide feedback banner.
    pub banner: Option<BannerNotice>,
    /// Chronological operational activity entries.
    pub activity_log: Vec<ActivityEntry>,
    /// Fixed-size zero-allocation hardware telemetry time-series per session.
    pub telemetry: TelemetryStore,
    /// Deterministic Idle Auto-Stop scheduler protecting Compute Units.
    pub idle_guard: IdleAutoStopManager,
    /// Hysteresis-guarded alert evaluator for VRAM, cells, and disconnects.
    pub alerts: AlertEvaluator,
    /// Currently subscribed `(account_id, session_name)` telemetry stream.
    pub active_telemetry_target: Option<(String, String)>,
    pub(crate) telemetry_delayed: bool,
    telemetry_retry_ms: u64,
    tray: Option<TrayService>,
    telemetry_pump_started: bool,
    guard_ticker_started: bool,
}

impl AppState {
    /// Constructs the initial application state, loads persisted settings,
    /// and starts the initial sidecar probe and account/session sync.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let settings_store = SettingsStore::default_location();
        let settings = settings_store.load();
        let idle_guard = IdleAutoStopManager::new(
            settings.idle_autostop_enabled,
            settings.idle_autostop_minutes,
            DEFAULT_IDLE_WARN_LEAD_SECS,
        );
        let alerts = AlertEvaluator::new(
            f64::from(settings.vram_alert_threshold_pct),
            settings.long_cell_notify_secs,
        );
        let mut state = Self {
            bridge: Arc::new(Mutex::new(None)),
            settings_store,
            settings,
            i18n: I18nCatalog::load(),
            snapshot: BridgeSnapshot::connecting(),
            accounts: Vec::new(),
            default_cli_available: false,
            usages: HashMap::new(),
            usage_errors: HashMap::new(),
            sessions: Vec::new(),
            selected_session_endpoint: None,
            selected_account_id: None,
            refreshing: false,
            busy_action: false,
            pending_oauth: None,
            modal_error: None,
            banner: None,
            activity_log: Vec::new(),
            telemetry: TelemetryStore::new(),
            idle_guard,
            alerts,
            active_telemetry_target: None,
            telemetry_delayed: false,
            telemetry_retry_ms: 0,
            tray: None,
            telemetry_pump_started: false,
            guard_ticker_started: false,
        };
        let initial_tray = state.build_tray_snapshot();
        state.tray = Some(TrayService::start(initial_tray));
        state.push_activity(NoticeLevel::Info, state.t("desk.ready").to_owned());
        state.trigger_probe_and_refresh(cx);
        state.ensure_telemetry_and_guards(cx);
        state
    }

    /// Resolves a localization key using the active language setting.
    pub fn t<'a>(&'a self, key: &'a str) -> &'a str {
        self.i18n.text(self.settings.language, key)
    }

    /// Returns the currently active UI language code.
    pub fn language(&self) -> LanguageCode {
        self.settings.language
    }

    /// Returns the total Compute Unit balance across all loaded accounts.
    pub fn total_ccu_balance(&self) -> f64 {
        self.usages
            .values()
            .map(|u| u.paid_compute_units_balance)
            .sum()
    }

    /// Returns the currently selected session if still present in `self.sessions`.
    pub fn selected_session(&self) -> Option<&SessionInfo> {
        let endpoint = self.selected_session_endpoint.as_deref()?;
        self.sessions.iter().find(|s| s.endpoint == endpoint)
    }

    /// Selects a session by its backend endpoint for inspection and live telemetry.
    pub fn select_session(&mut self, endpoint: String, cx: &mut Context<Self>) {
        self.selected_session_endpoint = Some(endpoint);
        self.sync_telemetry_subscription(cx);
        cx.notify();
    }

    /// Selects an account profile as the active context.
    pub fn select_account(&mut self, account_id: String, cx: &mut Context<Self>) {
        self.selected_account_id = Some(account_id);
        cx.notify();
    }

    /// Switches between Turkish and English instantly and persists the choice.
    pub fn toggle_language(&mut self, cx: &mut Context<Self>) {
        self.settings.language = self.settings.language.toggled();
        self.persist_settings();
        self.push_activity(
            NoticeLevel::Info,
            self.t("desk.language_changed").to_owned(),
        );
        self.refresh_tray_menu();
        cx.notify();
    }

    /// Toggles between Dark and Light `gpui-component` theme modes and persists it.
    pub fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next_pref = match self.settings.theme {
            ThemePreference::Dark => ThemePreference::Light,
            ThemePreference::Light => ThemePreference::Dark,
        };
        self.settings.theme = next_pref;
        let mode = match next_pref {
            ThemePreference::Dark => ThemeMode::Dark,
            ThemePreference::Light => ThemeMode::Light,
        };
        Theme::change(mode, Some(window), cx);
        crate::views::style::apply(cx);
        self.persist_settings();
        self.push_activity(NoticeLevel::Info, self.t("desk.theme_changed").to_owned());
        cx.notify();
    }

    /// Persists the serialized `DockAreaState` JSON snapshot to `settings.json`.
    pub fn save_dock_layout(&mut self, layout_json: Value) {
        self.settings.dock_layout = Some(layout_json);
        self.persist_settings();
    }

    /// Clears the saved dock layout so defaults take effect on reset.
    pub fn clear_dock_layout(&mut self) {
        self.settings.dock_layout = None;
        self.persist_settings();
    }

    /// Appends a bounded activity entry to the bottom log drawer.
    pub fn push_activity(&mut self, level: NoticeLevel, message: impl Into<String>) {
        if self.activity_log.len() >= MAX_ACTIVITY_ENTRIES {
            self.activity_log.remove(0);
        }
        let time = match time::OffsetDateTime::now_local() {
            Ok(now) => format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second()),
            Err(_) => {
                let utc = time::OffsetDateTime::now_utc();
                format!("{:02}:{:02} UTC", utc.hour(), utc.minute())
            }
        };
        self.activity_log.push(ActivityEntry {
            time,
            level,
            message: message.into(),
        });
    }

    /// Clears all entries in the activity log drawer.
    pub fn clear_activity(&mut self, cx: &mut Context<Self>) {
        self.activity_log.clear();
        cx.notify();
    }

    /// Dismisses the top workspace banner notice.
    pub fn clear_banner(&mut self, cx: &mut Context<Self>) {
        self.banner = None;
        cx.notify();
    }

    /// Clears any modal-local state before opening a fresh dialog.
    pub fn reset_modal_state(&mut self, cx: &mut Context<Self>) {
        self.pending_oauth = None;
        self.modal_error = None;
        cx.notify();
    }
    /// Runs one blocking bridge RPC on the GPUI background executor and applies
    /// its outcome back on the UI thread.
    ///
    /// Centralizes the lifecycle shared by every mutating action: rejects
    /// re-entry while `busy_action` is set, optionally clears stale modal
    /// errors, executes `call` against the lazily started bridge off the UI
    /// thread, then clears `busy_action`, runs `apply` with the typed result,
    /// and notifies observers. Callers supply only the RPC invocation and the
    /// result-specific UI updates, which keeps each action free of spawn and
    /// executor boilerplate.
    fn run_bridge_action<T>(
        &mut self,
        clear_modal_error: bool,
        cx: &mut Context<Self>,
        call: impl FnOnce(&BridgeHandle) -> Result<T, BridgeCallError> + Send + 'static,
        apply: impl FnOnce(&mut Self, Result<T, BridgeCallError>, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
    {
        if self.busy_action {
            return;
        }
        self.busy_action = true;
        if clear_modal_error {
            self.modal_error = None;
        }
        cx.notify();

        let shared_bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { with_bridge(&shared_bridge, call) })
                .await;

            let _ = this.update(cx, |state, cx| {
                state.busy_action = false;
                apply(state, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows a success banner and records the same message in the activity log.
    fn show_success_banner(&mut self, message: String) {
        self.banner = Some(BannerNotice::new(NoticeLevel::Success, message.clone()));
        self.push_activity(NoticeLevel::Success, message);
    }

    /// Reports a bridge failure as an error banner plus an activity-log entry.
    fn fail_with_banner(&mut self, err: BridgeCallError) {
        self.set_error_banner(err.message.clone());
        self.push_activity(NoticeLevel::Error, err.message);
    }

    /// Reports a bridge failure inside the active modal dialog and the log.
    fn fail_with_modal_error(&mut self, message: String) {
        self.modal_error = Some(message.clone());
        self.push_activity(NoticeLevel::Error, message);
    }

    fn format_bridge_error(&self, err: &BridgeCallError) -> String {
        match err.quota_kind {
            Some(QuotaFailureKind::TooManyAssignments) => {
                self.t("quota.too_many_assignments").to_owned()
            }
            Some(QuotaFailureKind::AcceleratorQuota) => {
                self.t("quota.accelerator_quota").to_owned()
            }
            Some(QuotaFailureKind::CapacityUnavailable) => {
                self.t("quota.capacity_unavailable").to_owned()
            }
            Some(QuotaFailureKind::AuthExpired) => self.t("quota.auth_expired").to_owned(),
            Some(QuotaFailureKind::Other) | None => err.message.clone(),
        }
    }

    fn set_error_banner(&mut self, message: String) {
        self.banner = Some(BannerNotice::new(NoticeLevel::Error, message));
    }

    fn persist_settings(&self) {
        if let Err(err) = self.settings_store.save(&self.settings) {
            warn!(%err, "Failed to persist app settings");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BannerNotice, NoticeLevel};

    #[test]
    fn banner_lifetime_depends_on_severity_and_restarts_on_replacement() {
        for (level, lifetime) in [
            (NoticeLevel::Info, 4_000),
            (NoticeLevel::Success, 4_000),
            (NoticeLevel::Warning, 8_000),
            (NoticeLevel::Error, 8_000),
        ] {
            let mut notice = BannerNotice::new(level, "test".to_owned());
            let deadline = notice.created_ms + lifetime;
            assert!(!notice.expired(deadline - 1));
            assert!(notice.expired(deadline));
            notice.created_ms = deadline - 1;
            assert!(!notice.expired(deadline));
        }
    }
}
