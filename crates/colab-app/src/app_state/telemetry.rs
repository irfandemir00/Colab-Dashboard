// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Live hardware telemetry subscription lifecycle, Idle Auto-Stop scheduler,
//! alert evaluation, Windows Toast delivery, and System Tray synchronization.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use colab_core::{AlertEvent, GuardAction};
use colab_protocol::{
    KernelExecutionState, SidecarEvent, TelemetrySubscribeParams, TelemetryUnsubscribeParams,
};
use gpui::Context;

use super::{AppState, BannerNotice, NoticeLevel};
use crate::bridge::{
    acquire_client, call_telemetry_subscribe, call_telemetry_unsubscribe, with_bridge,
};
use crate::tray::{ToastLevel, TrayEvent, TrayMenuSnapshot};

/// Returns the current Unix epoch timestamp in milliseconds.
pub(crate) fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl AppState {
    /// Starts the sidecar telemetry/status event pump and the 1-second
    /// Idle Auto-Stop + tray synchronization ticker once.
    pub fn ensure_telemetry_and_guards(&mut self, cx: &mut Context<Self>) {
        self.ensure_telemetry_event_pump(cx);
        self.ensure_guard_ticker(cx);
    }

    /// Synchronizes the Idle Auto-Stop tracker and subscribes to telemetry for
    /// the currently selected session (or auto-selects the first active session).
    pub fn sync_telemetry_and_guards(&mut self, cx: &mut Context<Self>) {
        let now = now_epoch_ms();
        self.idle_guard.sync_sessions(&self.sessions, now);

        if self.selected_session_endpoint.is_none()
            && let Some(first) = self.sessions.first()
        {
            self.selected_session_endpoint = Some(first.endpoint.clone());
        }

        self.sync_telemetry_subscription(cx);
        self.refresh_tray_menu();
    }

    /// Ensures the Python sidecar is actively streaming telemetry for the
    /// selected session at the configured polling interval.
    pub fn sync_telemetry_subscription(&mut self, cx: &mut Context<Self>) {
        let desired = self.selected_session().map(|s| {
            let key = if s.status == colab_protocol::SessionRuntimeStatus::Orphaned {
                &s.endpoint
            } else {
                &s.name
            };
            (s.account_id.clone(), key.clone())
        });

        if desired == self.active_telemetry_target {
            return;
        }

        let previous = self.active_telemetry_target.take();
        self.active_telemetry_target = desired.clone();
        self.telemetry_delayed = false;
        self.telemetry_retry_ms = now_epoch_ms() + 12_000;

        let shared_bridge = Arc::clone(&self.bridge);
        let interval = f64::from(self.settings.telemetry_interval_secs.clamp(2, 5));

        cx.spawn(async move |_this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move {
                    if let Some((prev_acct, prev_sess)) = previous {
                        let _ = call_telemetry_unsubscribe(
                            &shared_bridge,
                            TelemetryUnsubscribeParams {
                                account_id: Some(prev_acct),
                                session: Some(prev_sess),
                            },
                        );
                    }
                    if let Some((acct, sess)) = desired {
                        let _ = call_telemetry_subscribe(
                            &shared_bridge,
                            TelemetrySubscribeParams {
                                account_id: acct,
                                session: sess,
                                interval_secs: interval,
                            },
                        );
                    }
                })
                .await;
        })
        .detach();
    }

    /// Updates the telemetry polling cadence (`2..=5` seconds), persists it,
    /// and re-subscribes the active session immediately.
    pub fn set_telemetry_interval(&mut self, secs: u8, cx: &mut Context<Self>) {
        let clamped = secs.clamp(2, 5);
        if self.settings.telemetry_interval_secs == clamped {
            return;
        }
        self.settings.telemetry_interval_secs = clamped;
        self.persist_settings();
        self.refresh_telemetry_stream(cx);
        cx.notify();
    }

    fn refresh_telemetry_stream(&mut self, cx: &mut Context<Self>) {
        if let Some((acct, sess)) = self.active_telemetry_target.clone() {
            let shared_bridge = Arc::clone(&self.bridge);
            let interval = f64::from(self.settings.telemetry_interval_secs.clamp(2, 5));
            cx.spawn(async move |_this, cx| {
                let _ = cx
                    .background_executor()
                    .spawn(async move {
                        let _ = call_telemetry_subscribe(
                            &shared_bridge,
                            TelemetrySubscribeParams {
                                account_id: acct,
                                session: sess,
                                interval_secs: interval,
                            },
                        );
                    })
                    .await;
            })
            .detach();
        }
    }

    /// Enables or disables global Idle Auto-Stop protection and persists it.
    pub fn toggle_idle_autostop(&mut self, cx: &mut Context<Self>) {
        self.settings.idle_autostop_enabled = !self.settings.idle_autostop_enabled;
        self.idle_guard.enabled = self.settings.idle_autostop_enabled;
        self.persist_settings();
        self.push_activity(
            NoticeLevel::Info,
            format!(
                "Idle Auto-Stop {}",
                if self.idle_guard.enabled {
                    "enabled"
                } else {
                    "disabled"
                }
            ),
        );
        cx.notify();
    }

    /// Updates the global Idle Auto-Stop timeout in minutes (`15`, `30`, `60`, etc.).
    pub fn set_idle_autostop_minutes(&mut self, minutes: u32, cx: &mut Context<Self>) {
        let clamped = minutes.max(1);
        self.settings.idle_autostop_minutes = clamped;
        self.settings.idle_autostop_enabled = true;
        self.idle_guard.enabled = true;
        self.idle_guard.global_timeout_mins = clamped;
        self.persist_settings();
        self.push_activity(
            NoticeLevel::Info,
            format!("Idle Auto-Stop timeout set to {clamped} min"),
        );
        cx.notify();
    }

    /// Sets or clears a per-session Idle Auto-Stop exemption/override.
    pub fn toggle_session_autostop_exempt(&mut self, endpoint: String, cx: &mut Context<Self>) {
        if self.idle_guard.effective_timeout_mins(&endpoint).is_some() {
            self.idle_guard.set_session_override(endpoint, None);
        } else {
            self.idle_guard.clear_session_override(&endpoint);
            if !self.idle_guard.enabled {
                self.idle_guard
                    .set_session_override(endpoint, Some(self.settings.idle_autostop_minutes));
            }
        }
        cx.notify();
    }

    /// Enables or disables Windows Toast desktop notifications and persists it.
    pub fn toggle_notifications(&mut self, cx: &mut Context<Self>) {
        self.settings.notifications_enabled = !self.settings.notifications_enabled;
        self.persist_settings();
        cx.notify();
    }

    /// Dispatches a Windows Toast notification if desktop notifications are enabled.
    pub fn notify_toast(&mut self, title: String, body: String, level: ToastLevel) {
        if !self.settings.notifications_enabled {
            return;
        }
        if let Some(tray) = self.tray.as_mut() {
            tray.send_toast(title, body, level);
        }
    }

    /// Evaluates a completed notebook cell and dispatches a Windows Toast when
    /// it ran longer than the configured threshold or ended in an error.
    pub fn notify_cell_finished(
        &mut self,
        session: &str,
        duration_ms: u64,
        error_summary: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(alert) = self
            .alerts
            .evaluate_cell_finished(session, duration_ms, error_summary)
        {
            self.dispatch_alert(alert, cx);
        }
    }

    /// Drains any pending user actions clicked in the Windows System Tray menu.
    pub fn drain_tray_events(&self) -> Vec<TrayEvent> {
        self.tray
            .as_ref()
            .map_or_else(Vec::new, crate::tray::TrayService::drain_events)
    }

    /// Updates the Windows System Tray tooltip and context menu counters.
    pub fn refresh_tray_menu(&mut self) {
        let snapshot = self.build_tray_snapshot();
        if let Some(tray) = self.tray.as_mut() {
            tray.update_menu(snapshot);
        }
    }

    /// Builds the localized tray tooltip and context menu snapshot from live state.
    pub(crate) fn build_tray_snapshot(&self) -> TrayMenuSnapshot {
        let active_sessions = self.sessions.len();
        let active_gpus = self
            .sessions
            .iter()
            .filter(|s| s.accelerator.is_accelerated())
            .count();
        let total_ccu = self.total_ccu_balance();

        TrayMenuSnapshot {
            tooltip: format!(
                "{} — {} GPU · {:.1} CCU",
                self.t("tray.tooltip_prefix"),
                active_gpus,
                total_ccu
            ),
            status_line: format!(
                "{}: {}  |  {}: {}",
                self.t("tray.active_gpus"),
                active_gpus,
                self.t("tray.active_sessions"),
                active_sessions
            ),
            balance_line: format!("{}: {:.2} CCU", self.t("tray.balance"), total_ccu),
            show_label: self.t("tray.show_dashboard").to_owned(),
            stop_all_label: self.t("tray.stop_all_vms").to_owned(),
            quit_label: self.t("tray.quit").to_owned(),
        }
    }

    /// Deterministically shuts down the Windows System Tray helper and sends
    /// `bridge.shutdown` to the Python sidecar so zero orphan processes remain.
    pub fn shutdown_background_services(&mut self) {
        self.tray.take();
        if let Ok(mut guard) = self.bridge.lock() {
            guard.take();
        }
    }

    /// Stops all active Colab sessions across every connected account and quits
    /// the application once the sidecar confirms termination.
    pub fn stop_all_sessions_and_quit(&mut self, cx: &mut Context<Self>) {
        let shared_bridge = Arc::clone(&self.bridge);
        self.busy_action = true;
        cx.notify();

        cx.spawn(async move |_this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move {
                    with_bridge(&shared_bridge, |handle| handle.stop_all_sessions(None))
                })
                .await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    fn ensure_telemetry_event_pump(&mut self, cx: &mut Context<Self>) {
        if self.telemetry_pump_started {
            return;
        }
        self.telemetry_pump_started = true;
        let shared_bridge = Arc::clone(&self.bridge);

        cx.spawn(async move |this, cx| {
            let sub_result = cx
                .background_executor()
                .spawn(async move {
                    let (rt, client) = acquire_client(&shared_bridge)?;
                    Ok::<_, crate::bridge::BridgeCallError>((rt, client.subscribe_events()))
                })
                .await;

            let Ok((rt, mut rx)) = sub_result else {
                let _ = this.update(cx, |state, _| {
                    state.telemetry_pump_started = false;
                });
                return;
            };

            loop {
                let rt_clone = rt.clone();
                let next_event = cx
                    .background_executor()
                    .spawn(async move {
                        let res = rt_clone.block_on(async { rx.recv().await });
                        (rx, res)
                    })
                    .await;

                rx = next_event.0;
                match next_event.1 {
                    Ok(ev) => {
                        let alive = this.update(cx, |state, cx| {
                            state.handle_sidecar_event(ev, cx);
                        });
                        if alive.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }

            let _ = this.update(cx, |state, _| {
                state.telemetry_pump_started = false;
            });
        })
        .detach();
    }

    fn handle_sidecar_event(&mut self, event: SidecarEvent, cx: &mut Context<Self>) {
        match event {
            SidecarEvent::TelemetrySample(sample) => {
                if self
                    .active_telemetry_target
                    .as_ref()
                    .is_some_and(|(account, session)| {
                        account == &sample.account_id && session == &sample.session
                    })
                {
                    self.telemetry_delayed = false;
                    self.telemetry_retry_ms = now_epoch_ms() + 12_000;
                }
                let alert = self.alerts.evaluate_telemetry(&sample);
                self.telemetry.record(sample);
                if let Some(ev) = alert {
                    self.dispatch_alert(ev, cx);
                }
                cx.notify();
            }
            SidecarEvent::KernelStatus(status) => {
                let now = now_epoch_ms();
                match status.state {
                    KernelExecutionState::Busy => {
                        self.idle_guard.mark_kernel_state(
                            &status.account_id,
                            &status.session,
                            true,
                            now,
                        );
                    }
                    KernelExecutionState::Idle => {
                        self.idle_guard.mark_kernel_state(
                            &status.account_id,
                            &status.session,
                            false,
                            now,
                        );
                    }
                    KernelExecutionState::Disconnected => {
                        let alert = self
                            .alerts
                            .evaluate_session_disconnected(&status.account_id, &status.session);
                        self.dispatch_alert(alert, cx);
                    }
                    KernelExecutionState::Starting => {}
                }
                cx.notify();
            }
            SidecarEvent::Ready { .. }
            | SidecarEvent::Log { .. }
            | SidecarEvent::KernelOutput(_)
            | SidecarEvent::PackageLog(_)
            | SidecarEvent::FileTransferProgress(_) => {}
        }
    }

    fn ensure_guard_ticker(&mut self, cx: &mut Context<Self>) {
        if self.guard_ticker_started {
            return;
        }
        self.guard_ticker_started = true;

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |state, cx| {
                    state.tick_guards(cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick_guards(&mut self, cx: &mut Context<Self>) {
        let now = now_epoch_ms();
        if self
            .banner
            .as_ref()
            .is_some_and(|notice| notice.expired(now))
        {
            self.clear_banner(cx);
        }
        if let Some((account, session)) = &self.active_telemetry_target
            && now >= self.telemetry_retry_ms
            && self
                .telemetry
                .history(account, session)
                .and_then(|ring| ring.latest())
                .is_none_or(|sample| now.saturating_sub(sample.timestamp_ms) >= 12_000)
        {
            self.telemetry_delayed = true;
            self.telemetry_retry_ms = now + 15_000;
            self.ensure_telemetry_event_pump(cx);
            self.refresh_telemetry_stream(cx);
            cx.notify();
        }
        let actions = self.idle_guard.tick(now);

        for action in actions {
            match action {
                GuardAction::WarnIdleAutoStop {
                    session,
                    remaining_secs,
                    ..
                } => {
                    let title = self.t("toast.autostop_warn_title").to_owned();
                    let body = self
                        .t("toast.autostop_warn_body")
                        .replace("{session}", &session)
                        .replace("{secs}", &remaining_secs.to_string());
                    self.banner = Some(BannerNotice::new(NoticeLevel::Warning, body.clone()));
                    self.push_activity(NoticeLevel::Warning, body.clone());
                    self.notify_toast(title, body, ToastLevel::Warning);
                }
                GuardAction::ExecuteIdleAutoStop {
                    account_id,
                    session,
                    ..
                } => {
                    let title = self.t("toast.autostop_exec_title").to_owned();
                    let body = self
                        .t("toast.autostop_exec_body")
                        .replace("{session}", &session);
                    self.push_activity(NoticeLevel::Warning, body.clone());
                    self.notify_toast(title, body, ToastLevel::Warning);
                    self.stop_session(account_id, session, cx);
                }
            }
        }

        self.refresh_tray_menu();
        if !self.sessions.is_empty() && self.idle_guard.enabled {
            cx.notify();
        }
    }

    fn dispatch_alert(&mut self, alert: AlertEvent, cx: &mut Context<Self>) {
        match alert {
            AlertEvent::VramHigh {
                session,
                vram_pct,
                used_mb,
                total_mb,
                ..
            } => {
                let title = self.t("toast.vram_high_title").to_owned();
                let body = self
                    .t("toast.vram_high_body")
                    .replace("{session}", &session)
                    .replace("{pct}", &format!("{vram_pct:.0}"))
                    .replace("{used}", &format!("{:.1}", used_mb / 1024.0))
                    .replace("{total}", &format!("{:.1}", total_mb / 1024.0));
                self.banner = Some(BannerNotice::new(NoticeLevel::Warning, body.clone()));
                self.push_activity(NoticeLevel::Warning, body.clone());
                self.notify_toast(title, body, ToastLevel::Warning);
            }
            AlertEvent::LongCellCompleted {
                session,
                duration_secs,
            } => {
                let title = self.t("toast.cell_done_title").to_owned();
                let body = self
                    .t("toast.cell_done_body")
                    .replace("{session}", &session)
                    .replace("{secs}", &duration_secs.to_string());
                self.push_activity(NoticeLevel::Success, body.clone());
                self.notify_toast(title, body, ToastLevel::Success);
            }
            AlertEvent::CellFailed {
                session,
                error_summary,
            } => {
                let title = self.t("toast.cell_error_title").to_owned();
                let body = self
                    .t("toast.cell_error_body")
                    .replace("{session}", &session)
                    .replace("{error}", &error_summary);
                self.push_activity(NoticeLevel::Error, body.clone());
                self.notify_toast(title, body, ToastLevel::Error);
            }
            AlertEvent::SessionDisconnected { session, .. } => {
                let title = self.t("toast.session_disconnected_title").to_owned();
                let body = self
                    .t("toast.session_disconnected_body")
                    .replace("{session}", &session);
                self.banner = Some(BannerNotice::new(NoticeLevel::Warning, body.clone()));
                self.push_activity(NoticeLevel::Warning, body.clone());
                self.notify_toast(title, body, ToastLevel::Error);
            }
        }
        cx.notify();
    }
}
