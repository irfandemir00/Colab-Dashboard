// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Bottom dock drawer rendering structured operational activity and sidecar logs.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use gpui_component::button::Button;
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::{ActiveTheme, h_flex, v_flex};

use crate::app_state::{AppState, NoticeLevel};

/// Stable panel registry identifier for [`ActivityPanel`].
pub const ACTIVITY_PANEL_NAME: &str = "ActivityPanel";

/// Dockable bottom drawer listing chronological desktop and sidecar events.
pub struct ActivityPanel {
    state: Entity<AppState>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl ActivityPanel {
    /// Creates a new [`ActivityPanel`] observing central [`AppState`].
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }
}

impl EventEmitter<PanelEvent> for ActivityPanel {}

impl Focusable for ActivityPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for ActivityPanel {
    fn panel_name(&self) -> &'static str {
        ACTIVITY_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for ActivityPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.state.read(cx).t("panel.activity").to_owned()
    }
}

impl Render for ActivityPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);
        let empty_text = app.t("activity.empty").to_owned();
        let clear_label = app.t("activity.clear").to_owned();
        let entries = app.activity_log.clone();
        let state_clear = self.state.clone();

        let header = h_flex().w_full().justify_end().child(
            Button::new("activity-clear-btn")
                .icon(crate::views::style::icon("eraser"))
                .label(clear_label)
                .on_click(move |_, _, cx| {
                    state_clear.update(cx, |s, cx| s.clear_activity(cx));
                }),
        );

        let mut list = v_flex().w_full().gap_1();
        if entries.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(empty_text),
            );
        } else {
            for entry in entries.into_iter().rev() {
                let (badge_color, tag) = match entry.level {
                    NoticeLevel::Info => (theme.muted_foreground, "INFO"),
                    NoticeLevel::Success => (theme.success, "OK"),
                    NoticeLevel::Warning => (theme.warning, "WARN"),
                    NoticeLevel::Error => (theme.danger, "ERR"),
                };
                list = list.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .py_2()
                        .px_3()
                        .flex_shrink_0()
                        .rounded(px(8.))
                        .bg(theme.secondary)
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(entry.time),
                        )
                        .child(
                            div()
                                .w(px(44.0))
                                .text_xs()
                                .text_color(badge_color)
                                .child(tag),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(entry.message),
                        ),
                );
            }
        }

        v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .bg(theme.background)
            .child(header)
            .child(
                list.id("activity-list")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll(),
            )
    }
}
