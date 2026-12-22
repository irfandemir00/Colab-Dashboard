// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Interactive GPUI notebook editor panel, cell actions, and rich output renderers.

pub mod dialogs;
pub mod output;
pub mod panel;

pub use dialogs::{open_notebook_file_dialog, save_notebook_as_dialog};
pub use panel::{NOTEBOOK_PANEL_NAME, NotebookPanel, register_notebook_keybindings};
