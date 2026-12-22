// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Left dock panel displaying connected Google accounts, Compute Unit balances,
//! hourly burn rates, one-click CLI import, and isolated profile management.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};

use crate::app_state::AppState;
use crate::views::modals::open_add_account_dialog;
use crate::views::style::icon;
use gpui_component::Sizable;

/// Stable panel registry identifier for [`AccountsPanel`].
pub const ACCOUNTS_PANEL_NAME: &str = "AccountsPanel";

/// Dockable sidebar panel listing all isolated Google Colab account profiles.
pub struct AccountsPanel {
    state: Entity<AppState>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl AccountsPanel {
    /// Creates a new [`AccountsPanel`] subscribed to central [`AppState`] updates.
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }
}

impl EventEmitter<PanelEvent> for AccountsPanel {}

impl Focusable for AccountsPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for AccountsPanel {
    fn panel_name(&self) -> &'static str {
        ACCOUNTS_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for AccountsPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.state.read(cx).t("panel.accounts").to_owned()
    }
}

impl Render for AccountsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);
        let add_label = app.t("accounts.add").to_owned();
        let import_label = app.t("accounts.import_cli").to_owned();
        let empty_title = app.t("accounts.empty_title").to_owned();
        let empty_desc = app.t("accounts.empty_desc").to_owned();
        let balance_label = app.t("accounts.balance_label").to_owned();
        let burn_label = app.t("accounts.burn_rate").to_owned();
        let units_suffix = app.t("accounts.units_suffix").to_owned();
        let per_hour = app.t("accounts.per_hour_suffix").to_owned();
        let remove_label = app.t("accounts.remove").to_owned();
        let imported_badge = app.t("accounts.imported_badge").to_owned();
        let usage_unavailable = app.t("accounts.usage_unavailable").to_owned();

        let accounts = app.accounts.clone();
        let usages = app.usages.clone();
        let usage_errors = app.usage_errors.clone();
        let selected_account_id = app.selected_account_id.clone();
        let cli_available = app.default_cli_available;
        let busy = app.busy_action;

        let state_for_add = self.state.clone();
        let state_for_import = self.state.clone();

        let mut actions = v_flex().w_full().gap_2().child(
            Button::new("accounts-add-btn")
                .primary()
                .icon(icon("user-plus"))
                .label(add_label)
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    open_add_account_dialog(state_for_add.clone(), window, cx);
                }),
        );

        if cli_available {
            actions = actions.child(
                Button::new("accounts-import-cli-btn")
                    .icon(icon("import"))
                    .label(import_label)
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        state_for_import.update(cx, |s, cx| s.import_default_cli(None, cx));
                    }),
            );
        }

        let mut list = v_flex().w_full().gap_2();
        if accounts.is_empty() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p_3()
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(440.))
                        .items_center()
                        .p_5()
                        .gap_3()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.secondary)
                        .child(
                            h_flex()
                                .size(px(50.))
                                .rounded(px(15.))
                                .justify_center()
                                .bg(theme.chart_3.opacity(0.12))
                                .child(icon("users").with_size(px(24.)).text_color(theme.chart_3)),
                        )
                        .child(
                            div()
                                .text_center()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(empty_title),
                        )
                        .child(
                            div()
                                .text_center()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(empty_desc),
                        )
                        .child(actions.mt_2()),
                );
        } else {
            for (ix, acct) in accounts.into_iter().enumerate() {
                let is_selected = selected_account_id.as_deref() == Some(acct.id.as_str());
                let acct_id_select = acct.id.clone();
                let acct_id_remove = acct.id.clone();
                let state_select = self.state.clone();
                let state_remove = self.state.clone();

                let usage = usages.get(&acct.id);
                let usage_err = usage_errors.get(&acct.id);

                let mut badges = h_flex().gap_1().child(
                    div()
                        .px_2()
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme.background)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(acct.auth_method.badge_label()),
                );
                if acct.imported_from_default_cli {
                    badges = badges.child(
                        div()
                            .px_2()
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme.background)
                            .text_xs()
                            .text_color(theme.accent_foreground)
                            .child(imported_badge.clone()),
                    );
                }

                let metrics_row =
                    if let Some(u) = usage {
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap_2()
                            .justify_between()
                            .pt_1()
                            .child(div().text_xs().text_color(theme.success).child(format!(
                                "{balance_label}: {:.2} {units_suffix}",
                                u.paid_compute_units_balance
                            )))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                format!("{burn_label}: {:.2}{per_hour}", u.consumption_rate_hourly),
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .pt_1()
                            .text_xs()
                            .text_color(if usage_err.is_some() {
                                theme.warning
                            } else {
                                theme.muted_foreground
                            })
                            .child(usage_unavailable.clone())
                            .into_any_element()
                    };

                let card = v_flex()
                    .id(("account-card", ix))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .hover(|s| s.border_color(theme.primary))
                    .w_full()
                    .p_3()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(if is_selected {
                        theme.primary
                    } else {
                        theme.border
                    })
                    .on_click(move |_, _, cx| {
                        state_select
                            .update(cx, |s, cx| s.select_account(acct_id_select.clone(), cx));
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.foreground)
                                    .flex_1()
                                    .truncate()
                                    .child(acct.label),
                            )
                            .child(badges),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(acct.email.unwrap_or_else(|| acct.id.clone())),
                    )
                    .child(metrics_row)
                    .child(
                        h_flex().w_full().justify_end().pt_1().child(
                            Button::new(("remove-account", ix))
                                .ghost()
                                .icon(icon("user-minus"))
                                .label(remove_label.clone())
                                .disabled(busy)
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    state_remove.update(cx, |s, cx| {
                                        s.remove_account(acct_id_remove.clone(), cx);
                                    });
                                }),
                        ),
                    );

                list = list.child(card);
            }
        }

        v_flex()
            .size_full()
            .p_3()
            .gap_3()
            .bg(theme.background)
            .items_center()
            .child(actions.max_w(px(740.)))
            .child(
                list.max_w(px(740.))
                    .flex_1()
                    .min_h(px(0.))
                    .id("profiles")
                    .overflow_y_scroll(),
            )
    }
}
