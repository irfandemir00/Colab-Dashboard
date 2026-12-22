// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! GPUI rendering for [`FilesPanel`]: toolbar, drag-and-drop remote directory
//! list with transfer progress, and tabbed inline remote code editor.

use colab_protocol::{FileTransferDirection, RemoteEntryKind, RemoteFileEntry};
use gpui::prelude::FluentBuilder;
use gpui::{
    Context, ExternalPaths, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Editor;
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};

use super::{FilesPanel, SaveRemoteFile, dialogs};
use crate::views::style::icon;

impl Render for FilesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_active_editor(window, cx);
        let theme = cx.theme();
        let app = self.app_state.read(cx);

        let no_session_title = app.t("files.no_session_title").to_owned();
        let no_session_desc = app.t("files.no_session_desc").to_owned();
        let upload_file_lbl = app.t("files.upload_file").to_owned();
        let upload_folder_lbl = app.t("files.upload_folder").to_owned();
        let new_folder_lbl = app.t("files.new_folder").to_owned();
        let refresh_lbl = app.t("toolbar.refresh").to_owned();
        let empty_dir_lbl = app.t("files.empty_dir").to_owned();
        let drop_hint_lbl = app.t("files.drop_hint").to_owned();
        let edit_lbl = app.t("files.edit").to_owned();
        let download_lbl = app.t("files.download").to_owned();
        let delete_lbl = app.t("files.delete").to_owned();
        let save_lbl = app.t("files.save").to_owned();
        let editor_empty_lbl = app.t("files.editor_empty").to_owned();

        if self.bound_session_key.is_none() {
            return crate::views::style::runtime_prompt(
                &self.app_state,
                "folder",
                no_session_title,
                no_session_desc,
                cx,
            );
        }

        let panel_entity = cx.entity().clone();
        let toolbar = h_flex()
            .flex_wrap()
            .w_full()
            .px_3()
            .py_2()
            .justify_between()
            .items_center()
            .gap_2()
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("files-up-btn")
                            .icon(crate::views::style::icon("arrow-up"))
                            .disabled(self.loading || self.current_path == "/content")
                            .on_click(cx.listener(|this, _, _, cx| this.navigate_up(cx))),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .text_xs()
                            .text_color(theme.foreground)
                            .child(self.current_path.clone()),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("files-upload-file")
                            .primary()
                            .icon(crate::views::style::icon("file-up"))
                            .label(upload_file_lbl)
                            .disabled(self.transferring)
                            .on_click({
                                let p = panel_entity.clone();
                                move |_, _, cx| dialogs::open_upload_picker(p.clone(), false, cx)
                            }),
                    )
                    .child(
                        Button::new("files-upload-folder")
                            .label(upload_folder_lbl)
                            .disabled(self.transferring)
                            .on_click({
                                let p = panel_entity.clone();
                                move |_, _, cx| dialogs::open_upload_picker(p.clone(), true, cx)
                            }),
                    )
                    .child(
                        Button::new("files-mkdir-btn")
                            .icon(crate::views::style::icon("folder-plus"))
                            .label(new_folder_lbl)
                            .disabled(self.loading)
                            .on_click({
                                let p = panel_entity.clone();
                                move |_, window, cx| {
                                    dialogs::open_mkdir_dialog(p.clone(), window, cx)
                                }
                            }),
                    )
                    .child(
                        Button::new("files-refresh-btn")
                            .icon(crate::views::style::icon("refresh-cw"))
                            .tooltip(refresh_lbl)
                            .disabled(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_dir(cx))),
                    ),
            );

        let mut list_pane = v_flex()
            .id("file-list")
            .overflow_y_scroll()
            .w(gpui::relative(0.44))
            .max_w(px(460.))
            .h_full()
            .p_2()
            .gap_1()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.background)
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                let paths = dropped.paths().to_vec();
                if !paths.is_empty() {
                    this.upload_local_paths(paths, cx);
                }
            }));

        if let Some(prog) = &self.transfer_progress {
            let dir_tag = match prog.direction {
                FileTransferDirection::Upload => "UP",
                FileTransferDirection::Download => "DL",
            };
            let label = if let Some(pct) = prog
                .bytes_done
                .saturating_mul(100)
                .checked_div(prog.bytes_total)
            {
                format!(
                    "[{dir_tag}] {} ({pct}% · {}/{})",
                    prog.path,
                    format_bytes(prog.bytes_done),
                    format_bytes(prog.bytes_total)
                )
            } else {
                format!("[{dir_tag}] {}...", prog.path)
            };
            list_pane = list_pane.child(
                div()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.primary)
                    .text_xs()
                    .text_color(theme.foreground)
                    .child(label),
            );
        }

        if let Some(err) = &self.status_error {
            list_pane = list_pane.child(
                div()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.danger)
                    .text_xs()
                    .text_color(theme.danger)
                    .child(err.clone()),
            );
        }

        if self.entries.is_empty() {
            list_pane = list_pane.child(
                div()
                    .p_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(empty_dir_lbl),
            );
        } else {
            for (ix, entry) in self.entries.iter().enumerate() {
                let is_dir = entry.kind.is_directory();
                let badge = badge_for_entry(entry);
                let size_txt = entry.size.map(format_bytes).unwrap_or_default();
                let entry_open = entry.clone();
                let entry_dl = entry.clone();
                let entry_del_path = entry.path.clone();
                let editable = !is_dir && is_text_editable(&entry.name);

                let mut row = h_flex()
                    .id(("remote-file-row", ix))
                    .flex_shrink_0()
                    .w_full()
                    .px_2()
                    .py_1()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .rounded(px(6.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .id(("remote-file-open", ix))
                            .min_w(px(0.))
                            .when(is_dir || editable, |s| s.cursor_pointer())
                            .flex_1()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if is_dir {
                                    this.navigate_to(entry_open.path.clone(), cx);
                                } else if editable {
                                    this.open_remote_text_file(entry_open.clone(), cx);
                                }
                            }))
                            .child(
                                div()
                                    .px_1()
                                    .rounded(px(4.0))
                                    .bg(if is_dir {
                                        theme.primary
                                    } else {
                                        theme.background
                                    })
                                    .text_xs()
                                    .text_color(if is_dir {
                                        theme.primary_foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(badge),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.foreground)
                                            .truncate()
                                            .child(entry.name.clone()),
                                    )
                                    .when(!size_txt.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(size_txt),
                                        )
                                    }),
                            ),
                    );

                let mut row_actions = h_flex().items_center().gap_1();
                if editable {
                    let entry_edit = entry.clone();
                    row_actions = row_actions.child(
                        Button::new(("file-edit", ix))
                            .ghost()
                            .icon(icon("pencil"))
                            .tooltip(edit_lbl.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_remote_text_file(entry_edit.clone(), cx);
                            })),
                    );
                }
                if !is_dir {
                    let p_dl = panel_entity.clone();
                    row_actions = row_actions.child(
                        Button::new(("file-dl", ix))
                            .ghost()
                            .icon(icon("download"))
                            .tooltip(download_lbl.clone())
                            .on_click(move |_, _, cx| {
                                dialogs::open_download_picker(
                                    p_dl.clone(),
                                    entry_dl.path.clone(),
                                    entry_dl.name.clone(),
                                    cx,
                                );
                            }),
                    );
                }
                let p_del = panel_entity.clone();
                row_actions = row_actions.child(
                    Button::new(("file-del", ix))
                        .danger()
                        .ghost()
                        .icon(icon("trash"))
                        .tooltip(delete_lbl.clone())
                        .on_click(move |_, window, cx| {
                            dialogs::open_delete_confirm_dialog(
                                p_del.clone(),
                                entry_del_path.clone(),
                                window,
                                cx,
                            );
                        }),
                );

                row = row.child(row_actions);
                list_pane = list_pane.child(row);
            }
        }

        list_pane = list_pane.child(
            div()
                .mt_auto()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(drop_hint_lbl),
        );

        let mut editor_pane = v_flex().flex_1().h_full().bg(theme.background);
        if self.open_files.is_empty() {
            editor_pane = editor_pane.items_center().justify_center().p_6().child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(editor_empty_lbl),
            );
        } else {
            let mut tabs = h_flex()
                .w_full()
                .px_2()
                .py_1()
                .gap_1()
                .bg(theme.secondary)
                .border_b_1()
                .border_color(theme.border)
                .items_center();

            for (ix, file) in self.open_files.iter().enumerate() {
                let is_active = self.active_file_idx == Some(ix);
                let title = if file.dirty {
                    format!("{} *", file.name)
                } else {
                    file.name.clone()
                };
                tabs = tabs.child(
                    h_flex()
                        .id(("remote-tab", ix))
                        .px_2()
                        .py_1()
                        .gap_1()
                        .rounded(px(4.0))
                        .bg(if is_active {
                            theme.background
                        } else {
                            theme.secondary
                        })
                        .border_1()
                        .border_color(if is_active {
                            theme.primary
                        } else {
                            theme.border
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_file_idx = Some(ix);
                            cx.notify();
                        }))
                        .child(div().text_xs().text_color(theme.foreground).child(title))
                        .child(Button::new(("close-remote-tab", ix)).label("×").on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.close_file_tab(ix, cx);
                            }),
                        )),
                );
            }

            if let Some(active) = self.active_file_idx.and_then(|i| self.open_files.get(i)) {
                tabs = tabs.child(
                    div().ml_auto().child(
                        Button::new("save-remote-file-btn")
                            .primary()
                            .label(format!("{save_lbl} (Ctrl+S)"))
                            .disabled(!active.dirty || active.saving)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_active_remote_file(cx);
                            })),
                    ),
                );
            }

            editor_pane = editor_pane.child(tabs);
            if let Some(active) = self.active_file_idx.and_then(|i| self.open_files.get(i))
                && let Some(editor_state) = &active.editor
            {
                editor_pane = editor_pane.child(
                    div()
                        .flex_1()
                        .w_full()
                        .min_h(px(0.0))
                        .p_2()
                        .child(Editor::new(editor_state).h_full()),
                );
            }
        }

        v_flex()
            .size_full()
            .key_context("FilesPanel")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SaveRemoteFile, _, cx| {
                this.save_active_remote_file(cx);
            }))
            .bg(theme.background)
            .child(toolbar)
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.0))
                    .child(list_pane)
                    .child(editor_pane),
            )
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn badge_for_entry(entry: &RemoteFileEntry) -> &'static str {
    match entry.kind {
        RemoteEntryKind::Directory => "DIR",
        RemoteEntryKind::Notebook => "NB",
        RemoteEntryKind::File => match entry.name.rsplit('.').next().map(str::to_ascii_lowercase) {
            Some(ext) if ext == "py" => "PY",
            Some(ext) if ext == "json" => "JSON",
            Some(ext) if ext == "yaml" || ext == "yml" => "YAML",
            Some(ext) if ext == "md" => "MD",
            Some(ext) if ext == "sh" => "SH",
            Some(ext) if ext == "txt" || ext == "log" => "TXT",
            Some(ext) if ext == "csv" => "CSV",
            _ => "FILE",
        },
    }
}

fn is_text_editable(name: &str) -> bool {
    matches!(
        name.rsplit('.')
            .next()
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some(
            "py" | "json"
                | "yaml"
                | "yml"
                | "md"
                | "txt"
                | "sh"
                | "toml"
                | "cfg"
                | "ini"
                | "csv"
                | "log"
        )
    )
}
