// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Account-profile actions: default-CLI import, browser OAuth 2.0,
//! Application Default Credentials, and profile removal.
//!
//! Each action is a thin `run_bridge_action` invocation pairing one
//! [`BridgeHandle`] RPC with its success/error UI updates (banner, modal
//! error, selection, follow-up refresh, and modal close callback).

use gpui::{App, Context};

use super::{AppState, NoticeLevel};

impl AppState {
    /// Imports the default `google-colab-cli` account in one click.
    pub fn import_default_cli(&mut self, label: Option<String>, cx: &mut Context<Self>) {
        self.run_bridge_action(
            true,
            cx,
            move |handle| handle.import_default_cli(label),
            |state, result, cx| match result {
                Ok(profile) => {
                    state.show_success_banner(format!("Imported account '{}'", profile.label));
                    state.selected_account_id = Some(profile.id);
                    state.refresh_all(cx);
                }
                Err(err) => state.fail_with_banner(err),
            },
        );
    }

    /// Initiates a browser OAuth 2.0 flow and stores the pending flow state for code exchange.
    pub fn start_oauth(&mut self, label: String, open_browser: bool, cx: &mut Context<Self>) {
        self.run_bridge_action(
            true,
            cx,
            move |handle| handle.start_oauth(label, open_browser),
            |state, result, _cx| match result {
                Ok(flow) => {
                    state.pending_oauth = Some(flow);
                    state.push_activity(
                        NoticeLevel::Info,
                        "Started Google OAuth2 browser sign-in flow",
                    );
                }
                Err(err) => state.fail_with_modal_error(err.message),
            },
        );
    }

    /// Completes a pending OAuth 2.0 flow with the pasted authorization code.
    pub fn complete_oauth(
        &mut self,
        flow_id: String,
        authorization_code: String,
        on_success: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_bridge_action(
            true,
            cx,
            move |handle| handle.complete_oauth(flow_id, authorization_code),
            move |state, result, cx| match result {
                Ok(profile) => {
                    state.pending_oauth = None;
                    state.modal_error = None;
                    state.show_success_banner(format!(
                        "Connected Google account '{}'",
                        profile.label
                    ));
                    state.selected_account_id = Some(profile.id);
                    state.refresh_all(cx);
                    on_success(cx);
                }
                Err(err) => state.fail_with_modal_error(err.message),
            },
        );
    }

    /// Connects a profile backed by Google Application Default Credentials.
    pub fn add_adc_account(
        &mut self,
        label: String,
        on_success: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_bridge_action(
            true,
            cx,
            move |handle| handle.add_adc_account(label),
            move |state, result, cx| match result {
                Ok(profile) => {
                    state.modal_error = None;
                    state.show_success_banner(format!("Connected ADC account '{}'", profile.label));
                    state.selected_account_id = Some(profile.id);
                    state.refresh_all(cx);
                    on_success(cx);
                }
                Err(err) => state.fail_with_modal_error(err.message),
            },
        );
    }

    /// Removes an isolated account profile and refreshes the workspace.
    pub fn remove_account(&mut self, account_id: String, cx: &mut Context<Self>) {
        self.run_bridge_action(
            false,
            cx,
            move |handle| handle.remove_account(account_id),
            |state, result, cx| match result {
                Ok(removed) => {
                    state.push_activity(
                        NoticeLevel::Info,
                        format!("Removed account profile '{}'", removed.account_id),
                    );
                    state.refresh_all(cx);
                }
                Err(err) => state.fail_with_banner(err),
            },
        );
    }
}
