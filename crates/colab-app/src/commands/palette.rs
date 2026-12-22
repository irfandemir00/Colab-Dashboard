// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Searchable `Ctrl+K` command palette dialog and command dispatch.
//!
//! Renders the filterable [`PaletteCommand`] list over the active language
//! catalog and, on selection, closes the dialog and executes the command
//! against the app state, notebook state, or dock area.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, AppContext, Entity, Focusable, InteractiveElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::dock::{DockArea, DockPlacement};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, WindowExt, h_flex, v_flex};

use super::{LayoutResetHandler, PaletteCommand};
use crate::app_state::AppState;
use crate::notebook_state::NotebookState;
use crate::views::modals::{open_add_account_dialog, open_new_session_dialog};
use crate::views::notebook::{open_notebook_file_dialog, save_notebook_as_dialog};

type Navigate = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Opens the searchable `Ctrl+K` Command Palette modal dialog.
pub fn open_command_palette(
    state: Entity<AppState>,
    notebook_state: Entity<NotebookState>,
    dock_area: Entity<DockArea>,
    on_reset_layout: LayoutResetHandler,
    navigate: Navigate,
    window: &mut Window,
    cx: &mut App,
) {
    let placeholder = state.read(cx).t("palette.placeholder").to_owned();
    let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    let initial_focus = Cell::new(true);
    let dialog_id_holder: Rc<Cell<Option<gpui_component::dialog::DialogId>>> =
        Rc::new(Cell::new(None));
    let dialog_id_for_builder = Rc::clone(&dialog_id_holder);

    let id = window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            search_input.focus_handle(cx).focus(window, cx);
        }

        let query = search_input.read(cx).value().to_lowercase();
        let app_read = state.read(cx);
        let empty_label = app_read.t("palette.empty").to_owned();
        let items: Vec<(PaletteCommand, String, String)> = PaletteCommand::ALL
            .into_iter()
            .map(|cmd| {
                (
                    cmd,
                    app_read.t(cmd.title_key()).to_owned(),
                    app_read.t(cmd.desc_key()).to_owned(),
                )
            })
            .filter(|(_, title, desc)| {
                query.is_empty()
                    || title.to_lowercase().contains(&query)
                    || desc.to_lowercase().contains(&query)
            })
            .collect();
        let theme = cx.theme();

        let mut list = v_flex()
            .w_full()
            .gap_1()
            .id("palette-list")
            .overflow_y_scroll()
            .max_h(px(310.0));
        if items.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(empty_label),
            );
        } else {
            for (ix, (cmd, title, desc)) in items.into_iter().enumerate() {
                let state_exec = state.clone();
                let nb_exec = notebook_state.clone();
                let dock_exec = dock_area.clone();
                let reset_exec = Rc::clone(&on_reset_layout);
                let route = navigate.clone();
                let dlg_close = Rc::clone(&dialog_id_for_builder);

                list = list.child(
                    h_flex()
                        .id(("palette-item", ix))
                        .w_full()
                        .p_3()
                        .cursor_pointer()
                        .flex_shrink_0()
                        .justify_between()
                        .items_center()
                        .rounded(px(6.0))
                        .hover(|style| style.bg(theme.accent))
                        .on_click(move |_, window, cx| {
                            if let Some(id) = dlg_close.get() {
                                window.close_dialog_by_id(id, cx);
                            } else {
                                window.close_dialog(cx);
                            }
                            use PaletteCommand::*;
                            match cmd {
                                NewNotebook | OpenNotebook | SaveNotebook | RunAllCells
                                | InterruptKernel => route(false, window, cx),
                                ToggleLeftDock | ToggleRightDock | ToggleBottomDock
                                | ResetLayout => route(true, window, cx),
                                _ => {}
                            }
                            execute_command(
                                cmd,
                                &state_exec,
                                &nb_exec,
                                &dock_exec,
                                &reset_exec,
                                window,
                                cx,
                            );
                        })
                        .child(
                            v_flex()
                                .gap(px(2.0))
                                .child(div().text_sm().text_color(theme.foreground).child(title))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(desc),
                                ),
                        ),
                );
            }
        }

        dialog
            .w(px(560.0))
            .overlay(true)
            .overlay_closable(true)
            .close_button(false)
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(Input::new(&search_input))
                    .child(list),
            )
    });

    dialog_id_holder.set(Some(id));
}

fn execute_command(
    cmd: PaletteCommand,
    state: &Entity<AppState>,
    notebook_state: &Entity<NotebookState>,
    dock_area: &Entity<DockArea>,
    on_reset_layout: &LayoutResetHandler,
    window: &mut Window,
    cx: &mut App,
) {
    match cmd {
        PaletteCommand::NewNotebook => {
            notebook_state.update(cx, |nb, cx| nb.new_notebook(cx));
        }
        PaletteCommand::OpenNotebook => {
            open_notebook_file_dialog(notebook_state.clone(), cx);
        }
        PaletteCommand::SaveNotebook => {
            let saved = notebook_state.update(cx, |nb, cx| nb.save_active_in_place(cx));
            if !saved {
                save_notebook_as_dialog(notebook_state.clone(), cx);
            }
        }
        PaletteCommand::RunAllCells => {
            notebook_state.update(cx, |nb, cx| nb.run_all_cells(cx));
        }
        PaletteCommand::InterruptKernel => {
            notebook_state.update(cx, |nb, cx| nb.interrupt_active(cx));
        }
        PaletteCommand::NewSession => open_new_session_dialog(state.clone(), window, cx),
        PaletteCommand::AddAccount => open_add_account_dialog(state.clone(), window, cx),
        PaletteCommand::ImportCli => {
            state.update(cx, |s, cx| s.import_default_cli(None, cx));
        }
        PaletteCommand::RefreshAll => {
            state.update(cx, |s, cx| s.refresh_all(cx));
        }
        PaletteCommand::StopAllSessions => {
            state.update(cx, |s, cx| s.stop_all_sessions(None, cx));
        }
        PaletteCommand::ToggleIdleAutoStop => {
            state.update(cx, |s, cx| s.toggle_idle_autostop(cx));
        }
        PaletteCommand::ToggleNotifications => {
            state.update(cx, |s, cx| s.toggle_notifications(cx));
        }
        PaletteCommand::MinimizeToTray => {
            window.minimize_window();
        }
        PaletteCommand::ToggleTheme => {
            state.update(cx, |s, cx| s.toggle_theme(window, cx));
        }
        PaletteCommand::ToggleLanguage => {
            state.update(cx, |s, cx| s.toggle_language(cx));
        }
        PaletteCommand::ToggleLeftDock => {
            dock_area.update(cx, |area, cx| {
                area.toggle_dock(DockPlacement::Left, window, cx);
            });
        }
        PaletteCommand::ToggleRightDock => {
            dock_area.update(cx, |area, cx| {
                area.toggle_dock(DockPlacement::Right, window, cx);
            });
        }
        PaletteCommand::ToggleBottomDock => {
            dock_area.update(cx, |area, cx| {
                area.toggle_dock(DockPlacement::Bottom, window, cx);
            });
        }
        PaletteCommand::ResetLayout => on_reset_layout(window, cx),
    }
}
