// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Background sidecar health probe and full accounts/usage/sessions sync.
//!
//! Unlike the mutating actions in the sibling `accounts` and `sessions`
//! modules, sync work is read-only and guarded by the `refreshing` flag, so
//! it keeps its own spawn lifecycle instead of using `run_bridge_action`.

use std::sync::Arc;

use gpui::Context;

use super::{AppState, NoticeLevel};
use crate::bridge::{BridgeSnapshot, ConnectionStatus, FullSyncPayload, with_bridge};

impl AppState {
    /// Runs a background sidecar health probe followed by a full account/session sync.
    pub fn trigger_probe_and_refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        self.snapshot.status = ConnectionStatus::Connecting;
        cx.notify();

        let shared_bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let probe_res = with_bridge(&shared_bridge, |handle| Ok(handle.probe()));
                    let snapshot = match probe_res {
                        Ok(snap) => snap,
                        Err(err) => BridgeSnapshot {
                            status: ConnectionStatus::Failed(err.message),
                            ping: None,
                            latency_ms: None,
                            diagnostics: None,
                        },
                    };
                    let sync_res = if snapshot.status == ConnectionStatus::Connected {
                        Some(with_bridge(&shared_bridge, |handle| handle.sync_all()))
                    } else {
                        None
                    };
                    (snapshot, sync_res)
                })
                .await;

            let _ = this.update(cx, |state, cx| {
                state.snapshot = outcome.0;
                if let Some(sync_res) = outcome.1 {
                    state.push_activity(
                        NoticeLevel::Success,
                        state.t("desk.bridge_ready").to_owned(),
                    );
                    match sync_res {
                        Ok(payload) => state.apply_sync_payload(payload, cx),
                        Err(err) => {
                            state.set_error_banner(err.message.clone());
                            state.push_activity(NoticeLevel::Error, err.message);
                        }
                    }
                } else if let ConnectionStatus::Failed(ref msg) = state.snapshot.status {
                    state.push_activity(NoticeLevel::Error, format!("Sidecar probe failed: {msg}"));
                }
                state.refreshing = false;
                state.ensure_telemetry_and_guards(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Refreshes accounts, Compute Unit balances, and active sessions in the background.
    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        cx.notify();

        let shared_bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { with_bridge(&shared_bridge, |handle| handle.sync_all()) })
                .await;

            let _ = this.update(cx, |state, cx| {
                match result {
                    Ok(payload) => {
                        state.apply_sync_payload(payload, cx);
                    }
                    Err(err) => {
                        state.set_error_banner(err.message.clone());
                        state.push_activity(NoticeLevel::Error, err.message);
                    }
                }
                state.refreshing = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_sync_payload(&mut self, payload: FullSyncPayload, cx: &mut Context<Self>) {
        self.accounts = payload.accounts.accounts;
        self.default_cli_available = payload.accounts.default_cli_available;

        self.usages.clear();
        for usage in payload.usage.usages {
            self.usages.insert(usage.account_id.clone(), usage);
        }
        self.usage_errors.clear();
        for err in payload.usage.errors {
            self.usage_errors.insert(err.account_id, err.message);
        }

        self.sessions = payload.sessions.sessions;
        for err in payload.sessions.errors {
            self.push_activity(
                NoticeLevel::Warning,
                format!(
                    "Sessions sync warning ({}): {}",
                    err.account_id, err.message
                ),
            );
        }

        if self.selected_account_id.is_none()
            && let Some(first) = self.accounts.first()
        {
            self.selected_account_id = Some(first.id.clone());
        }
        if let Some(ref ep) = self.selected_session_endpoint
            && !self.sessions.iter().any(|s| &s.endpoint == ep)
        {
            self.selected_session_endpoint = None;
        }
        self.push_activity(
            NoticeLevel::Info,
            self.t("desk.synced")
                .replace("{accounts}", &self.accounts.len().to_string())
                .replace("{sessions}", &self.sessions.len().to_string()),
        );
        self.sync_telemetry_and_guards(cx);
    }
}
