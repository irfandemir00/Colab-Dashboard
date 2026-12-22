// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Close-protection modal preventing accidental Compute Unit waste when the
//! user closes the main window while Colab GPU/TPU/CPU sessions are still active.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{App, Entity, ParentElement, Styled, Window, div, px};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Disableable, WindowExt, h_flex, v_flex};

use crate::app_state::AppState;
use crate::tray::ToastLevel;

/// Opens the Close Protection dialog when active Colab runtimes exist.
///
/// Offers four explicit choices:
/// 1. Stop all VMs and quit cleanly
/// 2. Leave VMs running and quit immediately
/// 3. Minimize to the Windows System Tray (keeping monitoring + Auto-Stop active)
/// 4. Cancel and return to the workspace
pub fn open_close_guard_dialog(
    state: Entity<AppState>,
    allow_direct_close: Rc<Cell<bool>>,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog_id_holder: Rc<Cell<Option<gpui_component::dialog::DialogId>>> =
        Rc::new(Cell::new(None));
    let dialog_id_for_builder = Rc::clone(&dialog_id_holder);

    let id = window.open_dialog(cx, move |dialog, _window, cx| {
        let app = state.read(cx);
        let title = app.t("close_guard.title").to_owned();
        let active_count = app.sessions.len();
        let gpu_count = app
            .sessions
            .iter()
            .filter(|s| s.accelerator.is_accelerated())
            .count();
        let summary = app
            .t("close_guard.body")
            .replace("{sessions}", &active_count.to_string())
            .replace("{gpus}", &gpu_count.to_string());
        let stop_and_quit_label = app.t("close_guard.stop_and_quit").to_owned();
        let leave_and_quit_label = app.t("close_guard.leave_and_quit").to_owned();
        let minimize_tray_label = app.t("close_guard.minimize_tray").to_owned();
        let cancel_label = app.t("close_guard.cancel").to_owned();
        let tray_toast_title = app.t("tray.minimized_title").to_owned();
        let tray_toast_body = app.t("tray.minimized_body").to_owned();
        let busy = app.busy_action;
        let theme = cx.theme();

        let state_stop = state.clone();
        let allow_stop = Rc::clone(&allow_direct_close);
        let dlg_stop = Rc::clone(&dialog_id_for_builder);

        let allow_leave = Rc::clone(&allow_direct_close);
        let dlg_leave = Rc::clone(&dialog_id_for_builder);

        let state_tray = state.clone();
        let dlg_tray = Rc::clone(&dialog_id_for_builder);

        let dlg_cancel = Rc::clone(&dialog_id_for_builder);

        dialog
            .w(px(520.0))
            .title(title)
            .overlay(true)
            .overlay_closable(true)
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .child(
                        div()
                            .p_3()
                            .rounded(px(8.0))
                            .bg(theme.secondary)
                            .border_1()
                            .border_color(theme.warning)
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(summary),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .child(
                                        Button::new("close-guard-stop-quit")
                                            .danger()
                                            .flex_1()
                                            .label(stop_and_quit_label)
                                            .disabled(busy)
                                            .on_click(move |_, window, cx| {
                                                close_this_dialog(&dlg_stop, window, cx);
                                                allow_stop.set(true);
                                                state_stop.update(cx, |s, cx| {
                                                    s.stop_all_sessions_and_quit(cx);
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("close-guard-tray")
                                            .primary()
                                            .flex_1()
                                            .label(minimize_tray_label)
                                            .on_click(move |_, window, cx| {
                                                close_this_dialog(&dlg_tray, window, cx);
                                                state_tray.update(cx, |s, _| {
                                                    s.notify_toast(
                                                        tray_toast_title.clone(),
                                                        tray_toast_body.clone(),
                                                        ToastLevel::Info,
                                                    );
                                                });
                                                window.minimize_window();
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        Button::new("close-guard-leave-quit")
                                            .label(leave_and_quit_label)
                                            .on_click(move |_, window, cx| {
                                                close_this_dialog(&dlg_leave, window, cx);
                                                allow_leave.set(true);
                                                cx.quit();
                                            }),
                                    )
                                    .child(
                                        Button::new("close-guard-cancel")
                                            .label(cancel_label)
                                            .on_click(move |_, window, cx| {
                                                close_this_dialog(&dlg_cancel, window, cx);
                                            }),
                                    ),
                            ),
                    ),
            )
    });

    dialog_id_holder.set(Some(id));
}

fn close_this_dialog(
    holder: &Rc<Cell<Option<gpui_component::dialog::DialogId>>>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(id) = holder.get() {
        window.close_dialog_by_id(id, cx);
    } else {
        window.close_dialog(cx);
    }
}
