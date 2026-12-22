// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Right dock panel inspecting the selected Colab session metadata and local
//! Python / `google-colab-cli` / SSH sidecar diagnostics.

use colab_protocol::SessionRuntimeStatus;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::{ActiveTheme, h_flex, v_flex};

use crate::app_state::AppState;

/// Stable panel registry identifier for [`InspectorPanel`].
pub const INSPECTOR_PANEL_NAME: &str = "InspectorPanel";

/// Dockable inspector panel displaying selected runtime details and diagnostics.
pub struct InspectorPanel {
    state: Entity<AppState>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl InspectorPanel {
    /// Creates a new [`InspectorPanel`] observing central [`AppState`].
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    fn kv_row(label: &str, value: String, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(label.to_owned()),
            )
            .child(div().text_xs().text_color(theme.foreground).child(value))
    }
}

impl EventEmitter<PanelEvent> for InspectorPanel {}

impl Focusable for InspectorPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for InspectorPanel {
    fn panel_name(&self) -> &'static str {
        INSPECTOR_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for InspectorPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.state.read(cx).t("panel.inspector").to_owned()
    }
}

impl Render for InspectorPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);

        let selected_title = app.t("inspector.selected_session").to_owned();
        let none_selected = app.t("inspector.none_selected").to_owned();
        let ep_label = app.t("inspector.endpoint").to_owned();
        let acct_label = app.t("inspector.account").to_owned();
        let hw_label = app.t("inspector.hardware").to_owned();
        let shape_label = app.t("inspector.memory_shape").to_owned();
        let status_label = app.t("inspector.status").to_owned();
        let kernel_label = app.t("inspector.kernel_id").to_owned();
        let diag_title = app.t("inspector.diagnostics").to_owned();
        let proto_label = app.t("inspector.protocol").to_owned();
        let pid_label = app.t("inspector.sidecar_pid").to_owned();
        let latency_label = app.t("inspector.ping_latency").to_owned();
        let python_label = app.t("inspector.python").to_owned();
        let cli_label = app.t("inspector.colab_cli").to_owned();
        let ssh_label = app.t("inspector.ssh").to_owned();
        let platform_label = app.t("inspector.platform").to_owned();
        let ready_text = app.t("inspector.ready").to_owned();
        let not_installed = app.t("inspector.not_installed").to_owned();
        let detected_text = app.t("inspector.detected").to_owned();
        let not_found = app.t("inspector.not_found").to_owned();
        let high_ram = app.t("sessions.shape_high_ram").to_owned();
        let standard = app.t("sessions.shape_standard").to_owned();
        let idle_text = app.t("sessions.status_idle").to_owned();
        let busy_text = app.t("sessions.status_busy").to_owned();
        let orphan_text = app.t("sessions.status_orphaned").to_owned();

        let selected = app.selected_session().cloned();
        let snapshot = app.snapshot.clone();

        let mut session_card = v_flex()
            .w_full()
            .p_4()
            .gap_2()
            .flex_shrink_0()
            .rounded(px(8.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .pb_1()
                    .text_sm()
                    .text_color(theme.foreground)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(selected_title),
            );

        if let Some(sess) = selected {
            let status_str = match sess.status {
                SessionRuntimeStatus::Idle => idle_text,
                SessionRuntimeStatus::Busy => busy_text,
                SessionRuntimeStatus::Orphaned => orphan_text,
            };
            let shape_str = if sess.machine_shape.is_high_ram() {
                high_ram
            } else {
                standard
            };
            session_card = session_card
                .child(Self::kv_row(&acct_label, sess.account_label, cx))
                .child(Self::kv_row(&ep_label, sess.endpoint, cx))
                .child(Self::kv_row(
                    &hw_label,
                    sess.accelerator.display_label().to_owned(),
                    cx,
                ))
                .child(Self::kv_row(&shape_label, shape_str, cx))
                .child(Self::kv_row(&status_label, status_str, cx))
                .child(Self::kv_row(
                    &kernel_label,
                    sess.kernel_id.unwrap_or_else(|| "—".to_owned()),
                    cx,
                ));
        } else {
            session_card = session_card.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(none_selected),
            );
        }

        let mut diag_card = v_flex()
            .w_full()
            .p_4()
            .gap_2()
            .flex_shrink_0()
            .rounded(px(8.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .pb_1()
                    .text_sm()
                    .text_color(theme.foreground)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(diag_title),
            );

        if let Some(ping) = snapshot.ping {
            let ms_text = snapshot
                .latency_ms
                .map_or_else(|| "—".to_owned(), |ms| format!("{ms} ms"));
            diag_card = diag_card
                .child(Self::kv_row(
                    &proto_label,
                    format!("JSON-RPC 2.0 (v{})", ping.protocol_version),
                    cx,
                ))
                .child(Self::kv_row(&pid_label, ping.pid.to_string(), cx))
                .child(Self::kv_row(&latency_label, ms_text, cx));
        }

        if let Some(diag) = snapshot.diagnostics {
            let cli_val = match diag.colab_cli_version {
                Some(ver) if diag.colab_cli_available => format!("v{ver} ({ready_text})"),
                Some(ver) => format!("v{ver}"),
                None => not_installed,
            };
            let ssh_val = if diag.ssh_available {
                detected_text
            } else {
                not_found
            };
            diag_card = diag_card
                .child(Self::kv_row(&python_label, diag.python_version, cx))
                .child(Self::kv_row(&cli_label, cli_val, cx))
                .child(Self::kv_row(&ssh_label, ssh_val, cx))
                .child(Self::kv_row(&platform_label, diag.platform, cx));
        }

        v_flex()
            .id("inspector-scroll")
            .overflow_y_scroll()
            .size_full()
            .p_3()
            .gap_3()
            .bg(theme.background)
            .child(session_card)
            .child(diag_card)
    }
}
