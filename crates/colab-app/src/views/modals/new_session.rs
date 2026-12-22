// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! New-session modal: account and accelerator selection, session naming,
//! high-RAM toggle, and localized quota-error guidance on allocation failure.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use colab_protocol::{AcceleratorKind, CreateSessionParams};
use gpui::{
    App, AppContext, Entity, Focusable, IntoElement, ParentElement, Styled, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, Disableable, WindowExt, h_flex, v_flex};

use crate::app_state::AppState;

/// Opens the "Start New Session" modal with account selection, session name,
/// hardware accelerator grid, High-RAM toggle, and localized quota error banner.
pub fn open_new_session_dialog(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
    state.update(cx, |s, cx| s.reset_modal_state(cx));

    let (name_placeholder, default_account_id) = {
        let read = state.read(cx);
        let acct = read
            .selected_account_id
            .clone()
            .or_else(|| read.accounts.first().map(|a| a.id.clone()));
        (read.t("sessions.modal_name_placeholder").to_owned(), acct)
    };

    let name_input = cx.new(|cx| InputState::new(window, cx).placeholder(name_placeholder));
    let selected_account: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(default_account_id));
    let selected_accelerator = Rc::new(Cell::new(AcceleratorKind::T4));
    let high_mem = Rc::new(Cell::new(false));
    let initial_focus = Cell::new(true);

    let dialog_id_holder: Rc<Cell<Option<gpui_component::dialog::DialogId>>> =
        Rc::new(Cell::new(None));
    let dialog_id_for_builder = Rc::clone(&dialog_id_holder);

    let id = window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            name_input.focus_handle(cx).focus(window, cx);
        }

        let app_read = state.read(cx);
        let title = app_read.t("sessions.modal_title").to_owned();
        let account_heading = app_read.t("sessions.modal_account").to_owned();
        let name_heading = app_read.t("sessions.modal_name").to_owned();
        let accel_heading = app_read.t("sessions.modal_accelerator").to_owned();
        let high_ram_label = app_read.t("sessions.modal_high_ram").to_owned();
        let high_ram_auto = app_read.t("sessions.modal_high_ram_auto").to_owned();
        let launch_label = if app_read.busy_action {
            app_read.t("sessions.modal_launching").to_owned()
        } else {
            app_read.t("sessions.modal_launch").to_owned()
        };
        let cancel_label = app_read.t("sessions.modal_cancel").to_owned();
        let no_accounts_hint = app_read.t("sessions.no_accounts_hint").to_owned();
        let accounts = app_read.accounts.clone();
        let modal_error = app_read.modal_error.clone();
        let busy = app_read.busy_action;
        let current_acc = selected_accelerator.get();
        let current_high_mem = high_mem.get();
        let current_account_id = selected_account.borrow().clone();
        let theme = cx.theme();

        let mut account_row = h_flex().flex_wrap().gap_2();
        if accounts.is_empty() {
            account_row = account_row.child(
                div()
                    .text_sm()
                    .text_color(theme.warning)
                    .child(no_accounts_hint),
            );
        } else {
            for (ix, acct) in accounts.iter().enumerate() {
                let is_selected = current_account_id.as_deref() == Some(acct.id.as_str());
                let acct_id = acct.id.clone();
                let acct_cell = Rc::clone(&selected_account);
                let label = match &acct.email {
                    Some(email) => format!("{} ({})", acct.label, email),
                    None => acct.label.clone(),
                };
                let mut btn = Button::new(("pick-acct", ix)).label(label);
                if is_selected {
                    btn = btn.primary();
                }
                account_row = account_row.child(btn.on_click(move |_, _, cx| {
                    *acct_cell.borrow_mut() = Some(acct_id.clone());
                    cx.refresh_windows();
                }));
            }
        }

        let mut accel_grid = h_flex().flex_wrap().gap_2();
        for (ix, kind) in AcceleratorKind::ALL.into_iter().enumerate() {
            let accel_cell = Rc::clone(&selected_accelerator);
            let glyph = match kind {
                AcceleratorKind::Cpu => "cpu",
                AcceleratorKind::V5e1 | AcceleratorKind::V6e1 => "microchip",
                _ => "gpu",
            };
            let mut btn = Button::new(("pick-accel", ix))
                .w(px(102.))
                .icon(crate::views::style::icon(glyph))
                .label(kind.display_label());
            if current_acc == kind {
                btn = btn.primary();
            }
            accel_grid = accel_grid.child(btn.on_click(move |_, _, cx| {
                accel_cell.set(kind);
                cx.refresh_windows();
            }));
        }

        let high_mem_cell = Rc::clone(&high_mem);
        let high_mem_section = if current_acc.is_high_mem_only() {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(high_ram_auto)
                .into_any_element()
        } else {
            let mut toggle_btn = Button::new("toggle-high-ram").label(if current_high_mem {
                format!("✓ {high_ram_label}")
            } else {
                high_ram_label
            });
            if current_high_mem {
                toggle_btn = toggle_btn.primary();
            }
            toggle_btn
                .on_click(move |_, _, cx| {
                    high_mem_cell.set(!high_mem_cell.get());
                    cx.refresh_windows();
                })
                .into_any_element()
        };

        let mut body = v_flex()
            .w_full()
            .gap_4()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(account_heading),
                    )
                    .child(account_row),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(name_heading),
                    )
                    .child(Input::new(&name_input)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(accel_heading),
                    )
                    .child(accel_grid),
            )
            .child(high_mem_section);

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

        let dlg_cancel = Rc::clone(&dialog_id_for_builder);
        let dlg_launch = Rc::clone(&dialog_id_for_builder);
        let state_launch = state.clone();
        let name_for_launch = name_input.clone();
        let can_launch = current_account_id.is_some() && !busy;

        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap_2()
            .child(
                Button::new("cancel-new-session")
                    .label(cancel_label)
                    .on_click(move |_, window, cx| {
                        if let Some(id) = dlg_cancel.get() {
                            window.close_dialog_by_id(id, cx);
                        } else {
                            window.close_dialog(cx);
                        }
                    }),
            )
            .child(
                Button::new("launch-new-session")
                    .primary()
                    .icon(crate::views::style::icon("rocket"))
                    .label(launch_label)
                    .disabled(!can_launch)
                    .on_click(move |_, window, cx| {
                        let Some(account_id) = current_account_id.clone() else {
                            return;
                        };
                        let raw_name = name_for_launch.read(cx).value().trim().to_owned();
                        let name = if raw_name.is_empty() {
                            None
                        } else {
                            Some(raw_name)
                        };
                        let params = CreateSessionParams {
                            account_id,
                            name,
                            accelerator: current_acc,
                            high_mem: current_high_mem,
                        };
                        let win_handle = window.window_handle();
                        let close_id = dlg_launch.get();
                        state_launch.update(cx, |s, cx| {
                            s.create_session(
                                params,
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

        dialog
            .title(title)
            .w(px(560.0))
            .overlay(true)
            .overlay_closable(true)
            .child(body)
            .footer(footer)
    });

    dialog_id_holder.set(Some(id));
}
