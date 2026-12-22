// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! `Ctrl+K` Command Palette action, keyboard bindings, and searchable command
//! launcher for rapid desktop navigation.
//!
//! This module owns the `OpenCommandPalette` action, global keybinding
//! registration, and the strongly typed [`PaletteCommand`] catalog; the
//! palette dialog UI and dispatch live in the `palette` submodule.

use std::rc::Rc;

use gpui::{App, KeyBinding, Window, actions};

mod palette;

pub use palette::open_command_palette;

actions!(colab_dashboard, [OpenCommandPalette]);

/// Registers global keyboard shortcuts for the desktop studio (`Ctrl+K` / `Cmd+K`).
pub fn register_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-k", OpenCommandPalette, None),
        KeyBinding::new("cmd-k", OpenCommandPalette, None),
    ]);
}

/// Strongly typed command identifiers executable from the `Ctrl+K` Command Palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaletteCommand {
    NewNotebook,
    OpenNotebook,
    SaveNotebook,
    RunAllCells,
    InterruptKernel,
    NewSession,
    AddAccount,
    ImportCli,
    RefreshAll,
    StopAllSessions,
    ToggleIdleAutoStop,
    ToggleNotifications,
    MinimizeToTray,
    ToggleTheme,
    ToggleLanguage,
    ToggleLeftDock,
    ToggleRightDock,
    ToggleBottomDock,
    ResetLayout,
}

impl PaletteCommand {
    const ALL: [Self; 19] = [
        Self::NewNotebook,
        Self::OpenNotebook,
        Self::SaveNotebook,
        Self::RunAllCells,
        Self::InterruptKernel,
        Self::NewSession,
        Self::AddAccount,
        Self::ImportCli,
        Self::RefreshAll,
        Self::StopAllSessions,
        Self::ToggleIdleAutoStop,
        Self::ToggleNotifications,
        Self::MinimizeToTray,
        Self::ToggleTheme,
        Self::ToggleLanguage,
        Self::ToggleLeftDock,
        Self::ToggleRightDock,
        Self::ToggleBottomDock,
        Self::ResetLayout,
    ];

    const fn title_key(self) -> &'static str {
        match self {
            Self::NewNotebook => "palette.cmd_new_notebook",
            Self::OpenNotebook => "palette.cmd_open_notebook",
            Self::SaveNotebook => "palette.cmd_save_notebook",
            Self::RunAllCells => "palette.cmd_run_all",
            Self::InterruptKernel => "palette.cmd_interrupt",
            Self::NewSession => "palette.cmd_new_session",
            Self::AddAccount => "palette.cmd_add_account",
            Self::ImportCli => "palette.cmd_import_cli",
            Self::RefreshAll => "palette.cmd_refresh",
            Self::StopAllSessions => "palette.cmd_stop_all",
            Self::ToggleIdleAutoStop => "palette.cmd_toggle_autostop",
            Self::ToggleNotifications => "palette.cmd_toggle_toasts",
            Self::MinimizeToTray => "palette.cmd_minimize_tray",
            Self::ToggleTheme => "palette.cmd_toggle_theme",
            Self::ToggleLanguage => "palette.cmd_toggle_lang",
            Self::ToggleLeftDock => "palette.cmd_toggle_left",
            Self::ToggleRightDock => "palette.cmd_toggle_right",
            Self::ToggleBottomDock => "palette.cmd_toggle_bottom",
            Self::ResetLayout => "palette.cmd_reset_layout",
        }
    }

    const fn desc_key(self) -> &'static str {
        match self {
            Self::NewNotebook => "palette.cmd_new_notebook_desc",
            Self::OpenNotebook => "palette.cmd_open_notebook_desc",
            Self::SaveNotebook => "palette.cmd_save_notebook_desc",
            Self::RunAllCells => "palette.cmd_run_all_desc",
            Self::InterruptKernel => "palette.cmd_interrupt_desc",
            Self::NewSession => "palette.cmd_new_session_desc",
            Self::AddAccount => "palette.cmd_add_account_desc",
            Self::ImportCli => "palette.cmd_import_cli_desc",
            Self::RefreshAll => "palette.cmd_refresh_desc",
            Self::StopAllSessions => "palette.cmd_stop_all_desc",
            Self::ToggleIdleAutoStop => "palette.cmd_toggle_autostop_desc",
            Self::ToggleNotifications => "palette.cmd_toggle_toasts_desc",
            Self::MinimizeToTray => "palette.cmd_minimize_tray_desc",
            Self::ToggleTheme => "palette.cmd_toggle_theme_desc",
            Self::ToggleLanguage => "palette.cmd_toggle_lang_desc",
            Self::ToggleLeftDock => "palette.cmd_toggle_left_desc",
            Self::ToggleRightDock => "palette.cmd_toggle_right_desc",
            Self::ToggleBottomDock => "palette.cmd_toggle_bottom_desc",
            Self::ResetLayout => "palette.cmd_reset_layout_desc",
        }
    }
}

/// Callback invoked when the user triggers "Reset Dock Layout" from the palette.
pub type LayoutResetHandler = Rc<dyn Fn(&mut Window, &mut App)>;
