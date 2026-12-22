// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Native file pickers and confirmation/mkdir dialogs for [`FilesPanel`].

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, AppContext, Entity, Focusable, ParentElement, Styled, Window, div, px};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, WindowExt, h_flex, v_flex};

use super::FilesPanel;

/// Opens a native OS file picker to upload one or more files or a directory.
pub(super) fn open_upload_picker(panel: Entity<FilesPanel>, directories: bool, cx: &mut App) {
    let prompt_text = if directories {
        "Select a local folder to upload to Colab VM"
    } else {
        "Select local file(s) to upload to Colab VM"
    };
    let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: !directories,
        directories,
        multiple: !directories,
        prompt: Some(prompt_text.into()),
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = receiver.await
            && !paths.is_empty()
        {
            panel.update(cx, |p, cx| p.upload_local_paths(paths, cx));
        }
    })
    .detach();
}

/// Opens a native OS Save-As dialog to download a remote file locally.
pub(super) fn open_download_picker(
    panel: Entity<FilesPanel>,
    remote_path: String,
    suggested_name: String,
    cx: &mut App,
) {
    let default_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let receiver = cx.prompt_for_new_path(&default_dir, Some(&suggested_name));
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(local_path))) = receiver.await {
            panel.update(cx, |p, cx| {
                p.download_remote_file(remote_path, local_path, cx);
            });
        }
    })
    .detach();
}

/// Opens a modal dialog prompting for a new remote folder name.
pub(super) fn open_mkdir_dialog(panel: Entity<FilesPanel>, window: &mut Window, cx: &mut App) {
    let (title, placeholder, create_label, cancel_label) = {
        let p = panel.read(cx);
        let app = p.app_state.read(cx);
        (
            app.t("files.mkdir_title").to_owned(),
            app.t("files.mkdir_placeholder").to_owned(),
            app.t("files.mkdir_confirm").to_owned(),
            app.t("accounts.modal_cancel").to_owned(),
        )
    };
    let name_input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    let initial_focus = Cell::new(true);
    let dlg_holder: Rc<Cell<Option<gpui_component::dialog::DialogId>>> = Rc::new(Cell::new(None));
    let dlg_close_ok = Rc::clone(&dlg_holder);
    let dlg_close_cancel = Rc::clone(&dlg_holder);

    let id = window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            name_input.focus_handle(cx).focus(window, cx);
        }
        let theme = cx.theme();
        let panel_ok = panel.clone();
        let input_ok = name_input.clone();
        let ok_id = Rc::clone(&dlg_close_ok);
        let cancel_id = Rc::clone(&dlg_close_cancel);

        dialog
            .w(px(420.0))
            .overlay(true)
            .overlay_closable(true)
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .text_color(theme.foreground)
                            .child(title.clone()),
                    )
                    .child(Input::new(&name_input))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("mkdir-cancel")
                                    .label(cancel_label.clone())
                                    .on_click(move |_, window, cx| {
                                        if let Some(id) = cancel_id.get() {
                                            window.close_dialog_by_id(id, cx);
                                        } else {
                                            window.close_dialog(cx);
                                        }
                                    }),
                            )
                            .child(
                                Button::new("mkdir-confirm")
                                    .primary()
                                    .label(create_label.clone())
                                    .on_click(move |_, window, cx| {
                                        let name = input_ok.read(cx).value().trim().to_owned();
                                        if !name.is_empty() {
                                            panel_ok.update(cx, |p, cx| p.create_folder(name, cx));
                                        }
                                        if let Some(id) = ok_id.get() {
                                            window.close_dialog_by_id(id, cx);
                                        } else {
                                            window.close_dialog(cx);
                                        }
                                    }),
                            ),
                    ),
            )
    });
    dlg_holder.set(Some(id));
}

/// Opens a confirmation dialog before deleting a remote file or folder.
pub(super) fn open_delete_confirm_dialog(
    panel: Entity<FilesPanel>,
    remote_path: String,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, body, confirm_label, cancel_label) = {
        let p = panel.read(cx);
        let app = p.app_state.read(cx);
        (
            app.t("files.delete_title").to_owned(),
            app.t("files.delete_body").replace("{path}", &remote_path),
            app.t("files.delete").to_owned(),
            app.t("accounts.modal_cancel").to_owned(),
        )
    };
    let dlg_holder: Rc<Cell<Option<gpui_component::dialog::DialogId>>> = Rc::new(Cell::new(None));
    let dlg_ok = Rc::clone(&dlg_holder);
    let dlg_cancel = Rc::clone(&dlg_holder);

    let id = window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = cx.theme();
        let panel_ok = panel.clone();
        let target = remote_path.clone();
        let ok_id = Rc::clone(&dlg_ok);
        let cancel_id = Rc::clone(&dlg_cancel);

        dialog
            .w(px(440.0))
            .overlay(true)
            .overlay_closable(true)
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .text_color(theme.foreground)
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(body.clone()),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("del-cancel")
                                    .label(cancel_label.clone())
                                    .on_click(move |_, window, cx| {
                                        if let Some(id) = cancel_id.get() {
                                            window.close_dialog_by_id(id, cx);
                                        } else {
                                            window.close_dialog(cx);
                                        }
                                    }),
                            )
                            .child(
                                Button::new("del-confirm")
                                    .danger()
                                    .label(confirm_label.clone())
                                    .on_click(move |_, window, cx| {
                                        panel_ok.update(cx, |p, cx| {
                                            p.delete_remote_path(target.clone(), cx);
                                        });
                                        if let Some(id) = ok_id.get() {
                                            window.close_dialog_by_id(id, cx);
                                        } else {
                                            window.close_dialog(cx);
                                        }
                                    }),
                            ),
                    ),
            )
    });
    dlg_holder.set(Some(id));
}
