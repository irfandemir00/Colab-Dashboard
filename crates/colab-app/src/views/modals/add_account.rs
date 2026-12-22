// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Add-account modal: profile label, browser OAuth 2.0 authorization-code
//! exchange with clipboard paste, ADC connection, and default-CLI import.

use std::cell::Cell;
use std::rc::Rc;

use colab_protocol::AuthMethod;
use gpui::{
    App, AppContext, ClipboardItem, Entity, Focusable, ParentElement, Styled, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, Disableable, WindowExt, h_flex, v_flex};

use crate::app_state::AppState;

/// Opens the modal workflow for adding an isolated Google account via browser
/// OAuth 2.0 or Application Default Credentials (ADC).
pub fn open_add_account_dialog(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
    state.update(cx, |s, cx| s.reset_modal_state(cx));

    let label_placeholder = state
        .read(cx)
        .t("accounts.modal_label_placeholder")
        .to_owned();
    let code_placeholder = state
        .read(cx)
        .t("accounts.modal_code_placeholder")
        .to_owned();
    let label_input = cx.new(|cx| InputState::new(window, cx).placeholder(label_placeholder));
    let code_input = cx.new(|cx| InputState::new(window, cx).placeholder(code_placeholder));
    let selected_method = Rc::new(Cell::new(AuthMethod::OAuth2));
    let initial_focus = Cell::new(true);

    let dialog_id_holder: Rc<Cell<Option<gpui_component::dialog::DialogId>>> =
        Rc::new(Cell::new(None));
    let dialog_id_for_builder = Rc::clone(&dialog_id_holder);

    let id = window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            label_input.focus_handle(cx).focus(window, cx);
        }

        let app_read = state.read(cx);
        let title = app_read.t("accounts.modal_title").to_owned();
        let label_title = app_read.t("accounts.modal_label").to_owned();
        let oauth_label = app_read.t("accounts.modal_method_oauth").to_owned();
        let adc_label = app_read.t("accounts.modal_method_adc").to_owned();
        let start_oauth_label = app_read.t("accounts.modal_start_oauth").to_owned();
        let oauth_hint = app_read.t("accounts.modal_oauth_hint").to_owned();
        let code_label = app_read.t("accounts.modal_code_label").to_owned();
        let complete_label = app_read.t("accounts.modal_complete_oauth").to_owned();
        let add_adc_label = app_read.t("accounts.modal_add_adc").to_owned();
        let copy_url_label = app_read.t("accounts.modal_open_url").to_owned();
        let cancel_label = app_read.t("accounts.modal_cancel").to_owned();
        let pending_oauth = app_read.pending_oauth.clone();
        let modal_error = app_read.modal_error.clone();
        let busy = app_read.busy_action;
        let method = selected_method.get();
        let theme = cx.theme();

        let method_for_oauth = Rc::clone(&selected_method);
        let method_for_adc = Rc::clone(&selected_method);
        let state_for_start = state.clone();
        let state_for_complete = state.clone();
        let state_for_adc = state.clone();
        let label_for_start = label_input.clone();
        let label_for_adc = label_input.clone();
        let code_for_complete = code_input.clone();
        let dlg_for_close_cancel = Rc::clone(&dialog_id_for_builder);
        let dlg_for_complete = Rc::clone(&dialog_id_for_builder);
        let dlg_for_adc = Rc::clone(&dialog_id_for_builder);

        let mut body = v_flex()
            .w_full()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(label_title),
                    )
                    .child(Input::new(&label_input)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child({
                        let mut btn = Button::new("auth-method-oauth")
                            .icon(crate::views::style::icon("globe"))
                            .label(oauth_label);
                        if method == AuthMethod::OAuth2 {
                            btn = btn.primary();
                        }
                        btn.on_click(move |_, _, cx| {
                            method_for_oauth.set(AuthMethod::OAuth2);
                            cx.refresh_windows();
                        })
                    })
                    .child({
                        let mut btn = Button::new("auth-method-adc")
                            .icon(crate::views::style::icon("cloud"))
                            .label(adc_label);
                        if method == AuthMethod::Adc {
                            btn = btn.primary();
                        }
                        btn.on_click(move |_, _, cx| {
                            method_for_adc.set(AuthMethod::Adc);
                            cx.refresh_windows();
                        })
                    }),
            );

        if method == AuthMethod::OAuth2 {
            if let Some(ref flow) = pending_oauth {
                let auth_url_copy = flow.auth_url.clone();
                body = body
                    .child(
                        div()
                            .p_3()
                            .rounded(px(8.0))
                            .bg(theme.secondary)
                            .border_1()
                            .border_color(theme.border)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(oauth_hint),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .text_xs()
                                    .text_color(theme.accent_foreground)
                                    .child(flow.auth_url.clone()),
                            )
                            .child(
                                Button::new("copy-oauth-url")
                                    .icon(crate::views::style::icon("copy"))
                                    .label(copy_url_label)
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            auth_url_copy.clone(),
                                        ));
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.foreground)
                                    .child(code_label),
                            )
                            .child(Input::new(&code_input)),
                    );
            } else {
                body = body.child(
                    Button::new("start-oauth-flow")
                        .primary()
                        .icon(crate::views::style::icon("external-link"))
                        .label(start_oauth_label)
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            let label_text = label_for_start.read(cx).value().trim().to_owned();
                            let effective_label = if label_text.is_empty() {
                                "Google Account".to_owned()
                            } else {
                                label_text
                            };
                            state_for_start.update(cx, |s, cx| {
                                s.start_oauth(effective_label, true, cx);
                            });
                        }),
                );
            }
        }

        if let Some(ref err_text) = modal_error {
            body = body.child(
                div()
                    .w_full()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.danger)
                    .text_sm()
                    .text_color(theme.danger)
                    .child(err_text.clone()),
            );
        }

        let mut footer = h_flex().w_full().justify_end().gap_2().child(
            Button::new("cancel-add-account")
                .label(cancel_label)
                .on_click(move |_, window, cx| {
                    if let Some(id) = dlg_for_close_cancel.get() {
                        window.close_dialog_by_id(id, cx);
                    } else {
                        window.close_dialog(cx);
                    }
                }),
        );

        if method == AuthMethod::OAuth2
            && let Some(flow) = pending_oauth
        {
            let flow_id = flow.flow_id;
            footer = footer.child(
                Button::new("complete-oauth-flow")
                    .primary()
                    .icon(crate::views::style::icon("check"))
                    .label(complete_label)
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        let code = code_for_complete.read(cx).value().trim().to_owned();
                        if code.is_empty() {
                            return;
                        }
                        let win_handle = window.window_handle();
                        let close_id = dlg_for_complete.get();
                        state_for_complete.update(cx, |s, cx| {
                            s.complete_oauth(
                                flow_id.clone(),
                                code,
                                move |cx| {
                                    let _ = win_handle.update(cx, |_, window, cx| {
                                        if let Some(id) = close_id {
                                            window.close_dialog_by_id(id, cx);
                                        } else {
                                            window.close_dialog(cx);
                                        }
                                    });
                                },
                                cx,
                            );
                        });
                    }),
            );
        } else if method == AuthMethod::Adc {
            footer = footer.child(
                Button::new("submit-adc-account")
                    .primary()
                    .icon(crate::views::style::icon("cloud"))
                    .label(add_adc_label)
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        let label_text = label_for_adc.read(cx).value().trim().to_owned();
                        let effective_label = if label_text.is_empty() {
                            "ADC Account".to_owned()
                        } else {
                            label_text
                        };
                        let win_handle = window.window_handle();
                        let close_id = dlg_for_adc.get();
                        state_for_adc.update(cx, |s, cx| {
                            s.add_adc_account(
                                effective_label,
                                move |cx| {
                                    let _ = win_handle.update(cx, |_, window, cx| {
                                        if let Some(id) = close_id {
                                            window.close_dialog_by_id(id, cx);
                                        } else {
                                            window.close_dialog(cx);
                                        }
                                    });
                                },
                                cx,
                            );
                        });
                    }),
            );
        }

        dialog
            .title(title)
            .w(px(540.0))
            .overlay(true)
            .overlay_closable(true)
            .child(body)
            .footer(footer)
    });

    dialog_id_holder.set(Some(id));
}
