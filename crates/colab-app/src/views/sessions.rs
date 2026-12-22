// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Center dock panel presenting all active Google Colab sessions across every
//! connected account with hardware badges, status pills, and runtime controls.

use colab_protocol::SessionRuntimeStatus;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};

use crate::app_state::AppState;
use crate::views::modals::open_new_session_dialog;
use crate::views::style::icon;

/// Stable panel registry identifier for [`SessionsPanel`].
pub const SESSIONS_PANEL_NAME: &str = "SessionsPanel";

/// Dockable center workspace panel for managing Colab GPU/TPU/CPU sessions.
pub struct SessionsPanel {
    state: Entity<AppState>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl SessionsPanel {
    /// Creates a new [`SessionsPanel`] observing central [`AppState`].
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }
}

impl EventEmitter<PanelEvent> for SessionsPanel {}

impl Focusable for SessionsPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for SessionsPanel {
    fn panel_name(&self) -> &'static str {
        SESSIONS_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for SessionsPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.state.read(cx).t("panel.sessions").to_owned()
    }
}

impl Render for SessionsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);

        let title = app.t("sessions.title").to_owned();
        let start_new_label = app.t("sessions.start_new").to_owned();
        let stop_all_label = app.t("sessions.stop_all").to_owned();
        let empty_title = app.t("sessions.empty_title").to_owned();
        let empty_desc = app.t("sessions.empty_desc").to_owned();
        let no_accounts_hint = app.t("sessions.no_accounts_hint").to_owned();
        let restart_label = app.t("sessions.restart_kernel").to_owned();
        let open_web_label = app.t("sessions.open_web").to_owned();
        let stop_label = app.t("sessions.stop").to_owned();
        let shape_high_ram = app.t("sessions.shape_high_ram").to_owned();
        let shape_standard = app.t("sessions.shape_standard").to_owned();
        let idle_label = app.t("sessions.status_idle").to_owned();
        let busy_label = app.t("sessions.status_busy").to_owned();
        let orphan_label = app.t("sessions.status_orphaned").to_owned();

        let sessions = app.sessions.clone();
        let has_accounts = !app.accounts.is_empty();
        let selected_endpoint = app.selected_session_endpoint.clone();
        let busy = app.busy_action;

        let state_new = self.state.clone();
        let state_stop_all = self.state.clone();

        if sessions.is_empty() {
            return crate::views::style::runtime_prompt(
                &self.state,
                "cpu",
                empty_title,
                if has_accounts {
                    empty_desc
                } else {
                    no_accounts_hint
                },
                cx,
            );
        }

        let header = h_flex()
            .flex_wrap()
            .gap_2()
            .w_full()
            .justify_between()
            .items_center()
            .pb_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_lg()
                    .text_color(theme.foreground)
                    .child(format!("{title} ({})", sessions.len())),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("sessions-new-btn")
                            .primary()
                            .icon(icon("plus"))
                            .label(start_new_label)
                            .disabled(busy || !has_accounts)
                            .on_click(move |_, window, cx| {
                                open_new_session_dialog(state_new.clone(), window, cx);
                            }),
                    )
                    .child(
                        Button::new("sessions-stop-all-btn")
                            .danger()
                            .label(stop_all_label)
                            .disabled(busy || sessions.is_empty())
                            .on_click(move |_, _, cx| {
                                state_stop_all.update(cx, |s, cx| s.stop_all_sessions(None, cx));
                            }),
                    ),
            );

        let mut list = v_flex().w_full().gap_2();
        for (ix, sess) in sessions.into_iter().enumerate() {
            let is_selected = selected_endpoint.as_deref() == Some(sess.endpoint.as_str());
            let (status_color, status_text) = match sess.status {
                SessionRuntimeStatus::Idle => (theme.success, idle_label.clone()),
                SessionRuntimeStatus::Busy => (theme.warning, busy_label.clone()),
                SessionRuntimeStatus::Orphaned => (theme.muted_foreground, orphan_label.clone()),
            };

            let shape_text = if sess.machine_shape.is_high_ram() {
                shape_high_ram.clone()
            } else {
                shape_standard.clone()
            };

            let target_identifier = if sess.status == SessionRuntimeStatus::Orphaned {
                sess.endpoint.clone()
            } else {
                sess.name.clone()
            };

            let ep_select = sess.endpoint.clone();
            let acct_web = sess.account_id.clone();
            let target_web = target_identifier.clone();
            let acct_restart = sess.account_id.clone();
            let target_restart = target_identifier.clone();
            let acct_stop = sess.account_id.clone();
            let target_stop = target_identifier;

            let state_select = self.state.clone();
            let state_web = self.state.clone();
            let state_restart = self.state.clone();
            let state_stop = self.state.clone();

            let card = h_flex()
                .id(("session-row", ix))
                .cursor_pointer()
                .flex_wrap()
                .flex_shrink_0()
                .hover(|s| s.border_color(theme.primary))
                .w_full()
                .p_4()
                .justify_between()
                .items_center()
                .gap_3()
                .rounded(px(10.0))
                .bg(theme.secondary)
                .border_1()
                .border_color(if is_selected {
                    theme.primary
                } else {
                    theme.border
                })
                .on_click(move |_, _, cx| {
                    state_select.update(cx, |s, cx| s.select_session(ep_select.clone(), cx));
                })
                .child(
                    v_flex()
                        .max_w_full()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_base()
                                        .text_color(theme.foreground)
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(sess.name),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(theme.background)
                                        .text_xs()
                                        .text_color(theme.accent_foreground)
                                        .child(sess.account_label),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(theme.primary)
                                        .text_xs()
                                        .text_color(theme.primary_foreground)
                                        .child(sess.accelerator.display_label()),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(theme.background)
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(shape_text),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .py(px(1.0))
                                        .rounded(px(999.0))
                                        .bg(theme.background)
                                        .child(
                                            div().size(px(7.0)).rounded(px(999.0)).bg(status_color),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.foreground)
                                                .child(status_text),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "{} · {}",
                                    sess.endpoint,
                                    sess.account_email.unwrap_or_default()
                                )),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new(("open-web-session", ix))
                                .ghost()
                                .icon(icon("external-link"))
                                .tooltip(open_web_label.clone())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    state_web.update(cx, |s, cx| {
                                        s.open_session_in_browser(
                                            acct_web.clone(),
                                            target_web.clone(),
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .child(
                            Button::new(("restart-session", ix))
                                .ghost()
                                .icon(icon("rotate-cw"))
                                .tooltip(restart_label.clone())
                                .disabled(busy)
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    state_restart.update(cx, |s, cx| {
                                        s.restart_kernel(
                                            acct_restart.clone(),
                                            target_restart.clone(),
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .child(
                            Button::new(("stop-session", ix))
                                .danger()
                                .icon(icon("square"))
                                .label(stop_label.clone())
                                .disabled(busy)
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    state_stop.update(cx, |s, cx| {
                                        s.stop_session(acct_stop.clone(), target_stop.clone(), cx);
                                    });
                                }),
                        ),
                );

            list = list.child(card);
        }

        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .bg(theme.background)
            .child(header)
            .child(
                list.flex_1()
                    .min_h(px(0.))
                    .id("session-list")
                    .overflow_y_scroll(),
            )
    }
}
