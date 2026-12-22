// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Per-cell editor cards for [`NotebookPanel`]: run/edit/preview/clear
//! actions, execution-counter and duration badges, the code/Markdown editor
//! body, and the streamed-output region below each cell.

use colab_core::CellType;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Editor, Textarea};
use gpui_component::text::TextView;
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};

use super::{CellEditorHandle, NotebookPanel};
use crate::views::notebook::output::render_cell_outputs;

impl NotebookPanel {
    pub(super) fn render_cell_card(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let app = self.app_state.read(cx);
        let run_label = app.t("notebook.run_cell").to_owned();
        let edit_label = app.t("notebook.edit").to_owned();
        let preview_label = app.t("notebook.preview").to_owned();
        let clear_label = app.t("notebook.clear").to_owned();
        let type_py = app.t("notebook.type_code").to_owned();
        let type_md = app.t("notebook.type_markdown").to_owned();

        let nb = self.notebook_state.read(cx);
        let doc = nb.current_doc()?;
        let cell = doc.cells.get(ix)?.clone();
        let is_selected = doc.selected_cell == ix;
        let total_cells = doc.cells.len();

        let counter_badge = if cell.cell_type == CellType::Markdown {
            "MD".to_owned()
        } else if cell.running {
            "[*]".to_owned()
        } else if let Some(n) = cell.execution_count {
            format!("[{n}]")
        } else {
            "[ ]".to_owned()
        };

        let duration_text = cell.last_duration_ms.map(format_duration_ms);

        let nb_select = self.notebook_state.clone();
        let nb_run = self.notebook_state.clone();
        let nb_up = self.notebook_state.clone();
        let nb_down = self.notebook_state.clone();
        let nb_type = self.notebook_state.clone();
        let nb_preview = self.notebook_state.clone();
        let nb_add = self.notebook_state.clone();
        let nb_clear = self.notebook_state.clone();
        let nb_del = self.notebook_state.clone();

        let mut actions_row = h_flex().flex_wrap().items_center().gap_1();
        if cell.cell_type == CellType::Code {
            actions_row = actions_row.child(
                Button::new(("cell-run", ix))
                    .primary()
                    .icon(crate::views::style::icon("play"))
                    .tooltip(format!("{run_label}  ·  Ctrl+Enter"))
                    .disabled(cell.running)
                    .on_click(move |_, _, cx| {
                        nb_run.update(cx, |nb, cx| nb.run_cell(ix, false, cx));
                    }),
            );
        } else {
            let toggle_txt = if cell.markdown_preview {
                edit_label
            } else {
                preview_label
            };
            actions_row = actions_row.child(
                Button::new(("cell-md-toggle", ix))
                    .label(toggle_txt)
                    .on_click(move |_, _, cx| {
                        nb_preview.update(cx, |nb, cx| nb.toggle_markdown_preview(ix, cx));
                    }),
            );
        }

        actions_row = actions_row
            .child(
                Button::new(("cell-type", ix))
                    .ghost()
                    .icon(crate::views::style::icon(
                        if cell.cell_type == CellType::Code {
                            "code"
                        } else {
                            "text-align-start"
                        },
                    ))
                    .tooltip(app.t("notebook.switch").to_owned())
                    .label(if cell.cell_type == CellType::Code {
                        type_py
                    } else {
                        type_md
                    })
                    .on_click(move |_, _, cx| {
                        nb_type.update(cx, |nb, cx| nb.toggle_cell_type(ix, cx));
                    }),
            )
            .child(
                Button::new(("cell-up", ix))
                    .ghost()
                    .icon(crate::views::style::icon("arrow-up"))
                    .tooltip(app.t("notebook.up").to_owned())
                    .disabled(ix == 0)
                    .on_click(move |_, _, cx| {
                        nb_up.update(cx, |nb, cx| nb.move_cell(ix, true, cx));
                    }),
            )
            .child(
                Button::new(("cell-down", ix))
                    .ghost()
                    .icon(crate::views::style::icon("arrow-down"))
                    .tooltip(app.t("notebook.down").to_owned())
                    .disabled(ix + 1 >= total_cells)
                    .on_click(move |_, _, cx| {
                        nb_down.update(cx, |nb, cx| nb.move_cell(ix, false, cx));
                    }),
            )
            .child(
                Button::new(("cell-add-below", ix))
                    .ghost()
                    .icon(crate::views::style::icon("plus"))
                    .tooltip(app.t("notebook.add_code").to_owned())
                    .on_click(move |_, _, cx| {
                        nb_add.update(cx, |nb, cx| nb.insert_cell(ix + 1, CellType::Code, cx));
                    }),
            );

        if !cell.outputs.is_empty() {
            actions_row =
                actions_row.child(Button::new(("cell-clear", ix)).label(clear_label).on_click(
                    move |_, _, cx| {
                        nb_clear.update(cx, |nb, cx| nb.clear_cell_outputs(ix, cx));
                    },
                ));
        }

        actions_row = actions_row.child(
            Button::new(("cell-del", ix))
                .danger()
                .ghost()
                .icon(crate::views::style::icon("trash"))
                .tooltip(app.t("files.delete").to_owned())
                .on_click(move |_, _, cx| {
                    nb_del.update(cx, |nb, cx| nb.delete_cell(ix, cx));
                }),
        );

        let editor_body: AnyElement = match cell.cell_type {
            CellType::Code => match self.editors.get(&cell.id) {
                Some(CellEditorHandle::Code { state, .. }) => {
                    let line_count = cell.source.lines().count().clamp(4, 28);
                    let height_px = (line_count as f32 * 22.0) + 18.0;
                    Editor::new(state).h(px(height_px)).into_any_element()
                }
                _ => div()
                    .p_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(cell.source.clone())
                    .into_any_element(),
            },
            CellType::Markdown => {
                if cell.markdown_preview {
                    let preview_source = if cell.source.trim().is_empty() {
                        app.t("notebook.empty_md").to_owned()
                    } else {
                        cell.source.clone()
                    };
                    div()
                        .w_full()
                        .p_2()
                        .child(
                            TextView::markdown(("md-cell-preview", ix), preview_source)
                                .selectable(true),
                        )
                        .into_any_element()
                } else {
                    match self.editors.get(&cell.id) {
                        Some(CellEditorHandle::Markdown { state, .. }) => {
                            Textarea::new(state).into_any_element()
                        }
                        _ => div().p_2().child(cell.source.clone()).into_any_element(),
                    }
                }
            }
        };

        let mut header_left = h_flex().items_center().gap_2().child(
            div()
                .px_2()
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(theme.background)
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .text_color(if cell.running {
                    theme.warning
                } else {
                    theme.accent_foreground
                })
                .child(counter_badge),
        );

        if let Some(dur) = duration_text {
            header_left = header_left.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(dur),
            );
        }

        let mut card = v_flex()
            .id(("nb-cell-card", ix))
            .w_full()
            .p_3()
            .gap_2()
            .rounded(px(14.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(if cell.running {
                theme.warning
            } else if is_selected {
                theme.primary
            } else {
                theme.border
            })
            .on_click(move |_, _, cx| {
                nb_select.update(cx, |nb, cx| nb.select_cell(ix, cx));
            })
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        header_left.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "{:02}  /  {}",
                                    ix + 1,
                                    if cell.cell_type == CellType::Code {
                                        "Python"
                                    } else {
                                        "Markdown"
                                    }
                                )),
                        ),
                    )
                    .child(actions_row),
            )
            .child(editor_body);

        if !cell.outputs.is_empty() {
            card = card.child(render_cell_outputs(
                ix,
                &cell.outputs,
                cell.outputs_collapsed,
                &self.app_state,
                &self.notebook_state,
                cx,
            ));
        }

        Some(card.into_any_element())
    }
}

fn format_duration_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", ms as f64 / 1_000.0)
    }
}
