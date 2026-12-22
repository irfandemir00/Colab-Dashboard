// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Colab runtime session actions: allocation, stop, stop-all, and kernel restart.
//!
//! Creation failures additionally pass through `format_bridge_error` so quota
//! refusals surface localized guidance inside the modal instead of raw text.

use gpui::{App, Context};

use super::{AppState, NoticeLevel};

impl AppState {
    /// Allocates a new Colab runtime and maps quota errors to localized guidance.
    pub fn create_session(
        &mut self,
        params: colab_protocol::CreateSessionParams,
        on_success: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_bridge_action(
            true,
            cx,
            move |handle| handle.create_session(params),
            move |state, result, cx| match result {
                Ok(created) => {
                    let msg = format!(
                        "Started session '{}' ({})",
                        created.session.name,
                        created.session.accelerator.display_label()
                    );
                    state.selected_session_endpoint = Some(created.session.endpoint.clone());
                    state.show_success_banner(msg);
                    if let Some(notice) = created.notice {
                        state.push_activity(NoticeLevel::Warning, notice);
                    }
                    state.refresh_all(cx);
                    on_success(cx);
                }
                Err(err) => {
                    let localized = state.format_bridge_error(&err);
                    state.fail_with_modal_error(localized);
                }
            },
        );
    }

    /// Stops and unassigns a single Colab runtime session.
    pub fn stop_session(&mut self, account_id: String, session: String, cx: &mut Context<Self>) {
        self.run_bridge_action(
            false,
            cx,
            move |handle| handle.stop_session(account_id, session),
            |state, result, cx| match result {
                Ok(stopped) => {
                    state.show_success_banner(format!("Stopped session '{}'", stopped.session));
                    state.refresh_all(cx);
                }
                Err(err) => state.fail_with_banner(err),
            },
        );
    }

    /// Stops all active Colab runtimes across all connected accounts.
    pub fn stop_all_sessions(&mut self, account_id: Option<String>, cx: &mut Context<Self>) {
        self.run_bridge_action(
            false,
            cx,
            move |handle| handle.stop_all_sessions(account_id),
            |state, result, cx| match result {
                Ok(res) => {
                    state.show_success_banner(format!(
                        "Stopped {} active session(s)",
                        res.stopped_count
                    ));
                    for err in res.errors {
                        state.push_activity(
                            NoticeLevel::Warning,
                            format!("Account {}: {}", err.account_id, err.message),
                        );
                    }
                    state.refresh_all(cx);
                }
                Err(err) => state.fail_with_banner(err),
            },
        );
    }

    /// Restarts the Jupyter kernel for a live Colab session.
    pub fn restart_kernel(&mut self, account_id: String, session: String, cx: &mut Context<Self>) {
        self.run_bridge_action(
            false,
            cx,
            move |handle| handle.restart_kernel(account_id, session),
            |state, result, cx| match result {
                Ok(restarted) => {
                    state.show_success_banner(format!(
                        "Restarted kernel for '{}'",
                        restarted.session
                    ));
                    state.refresh_all(cx);
                }
                Err(err) => state.fail_with_banner(err),
            },
        );
    }

    /// Resolves the live Colab Web UI URL for an active session and opens it
    /// in the user's default browser without allocating a new VM.
    pub fn open_session_in_browser(
        &mut self,
        account_id: String,
        session: String,
        cx: &mut Context<Self>,
    ) {
        let shared = std::sync::Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let result =
                cx.background_executor()
                    .spawn(async move {
                        crate::bridge::call_session_web_url(&shared, account_id, session)
                    })
                    .await;

            let _ = this.update(cx, |state, cx| {
                match result {
                    Ok(web) => match crate::bridge::open_url_in_browser(&web.url) {
                        Ok(()) => {
                            state.show_success_banner(
                                state.t("sessions.opened_in_browser").to_owned(),
                            );
                        }
                        Err(err) => state.set_error_banner(err),
                    },
                    Err(err) => state.fail_with_banner(err),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
