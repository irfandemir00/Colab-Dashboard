// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Center dock panel implementing the full interactive Jupyter Notebook & Python
//! script editor with multi-tab management, syntax-highlighted code cells,
//! Markdown preview, live streaming outputs, and `Shift+Enter` / `Ctrl+Enter` /
//! `Ctrl+S` keyboard workflows.

use std::collections::{HashMap, HashSet};

use colab_core::CellType;
use colab_protocol::{KernelExecutionState, SessionRuntimeStatus};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyBinding, ParentElement, Render, StatefulInteractiveElement,
    Styled, Subscription, Window, actions, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::input::{EditorState, InputEvent, TextareaState};
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};

use crate::app_state::AppState;
use crate::notebook_state::NotebookState;
use crate::views::notebook::dialogs::{open_notebook_file_dialog, save_notebook_as_dialog};
use crate::views::style::icon;
mod cell_card;
/// Stable panel registry identifier for [`NotebookPanel`].
pub const NOTEBOOK_PANEL_NAME: &str = "NotebookPanel";

actions!(
    colab_notebook,
    [RunCellAndAdvance, RunCurrentCell, SaveActiveNotebook]
);

/// Registers global notebook shortcuts (`Shift+Enter`, `Ctrl+Enter`, `Ctrl+S`).
pub fn register_notebook_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("shift-enter", RunCellAndAdvance, Some("NotebookPanel")),
        KeyBinding::new("ctrl-enter", RunCurrentCell, Some("NotebookPanel")),
        KeyBinding::new("cmd-enter", RunCurrentCell, Some("NotebookPanel")),
        KeyBinding::new("ctrl-s", SaveActiveNotebook, Some("NotebookPanel")),
        KeyBinding::new("cmd-s", SaveActiveNotebook, Some("NotebookPanel")),
    ]);
}

enum CellEditorHandle {
    Code {
        state: Entity<EditorState>,
        _sub: Subscription,
    },
    Markdown {
        state: Entity<TextareaState>,
        _sub: Subscription,
    },
}

/// Dockable center workspace panel hosting interactive multi-tab notebooks.
pub struct NotebookPanel {
    app_state: Entity<AppState>,
    notebook_state: Entity<NotebookState>,
    focus_handle: FocusHandle,
    editors: HashMap<String, CellEditorHandle>,
    synced_structure_version: u64,
    _subscriptions: Vec<Subscription>,
}

impl NotebookPanel {
    /// Creates a new [`NotebookPanel`] bound to [`AppState`] and [`NotebookState`].
    pub fn new(
        app_state: Entity<AppState>,
        notebook_state: Entity<NotebookState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let app_sub = cx.observe(&app_state, |_, _, cx| cx.notify());
        let nb_sub = cx.observe(&notebook_state, |_, _, cx| cx.notify());
        Self {
            app_state,
            notebook_state,
            focus_handle: cx.focus_handle(),
            editors: HashMap::new(),
            synced_structure_version: 0,
            _subscriptions: vec![app_sub, nb_sub],
        }
    }

    fn sync_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nb = self.notebook_state.read(cx);
        let version = nb.structure_version;
        let Some(doc) = nb.current_doc() else {
            return;
        };

        let needs_rebuild = self.synced_structure_version != version || self.editors.is_empty();
        if !needs_rebuild {
            return;
        }

        let active_specs: Vec<(String, CellType, String)> = doc
            .cells
            .iter()
            .map(|c| (c.id.clone(), c.cell_type, c.source.clone()))
            .collect();
        let active_ids: HashSet<String> =
            active_specs.iter().map(|(id, _, _)| id.clone()).collect();

        self.editors.retain(|id, _| active_ids.contains(id));

        for (cell_id, cell_type, source) in active_specs {
            let type_matches = match self.editors.get(&cell_id) {
                Some(CellEditorHandle::Code { .. }) => cell_type == CellType::Code,
                Some(CellEditorHandle::Markdown { .. }) => cell_type == CellType::Markdown,
                None => false,
            };
            if type_matches {
                continue;
            }

            let handle = match cell_type {
                CellType::Code => {
                    let editor_state = cx.new(|cx| {
                        EditorState::new(window, cx)
                            .language("python")
                            .line_number(true)
                            .default_value(source)
                    });
                    let nb_ref = self.notebook_state.clone();
                    let cid = cell_id.clone();
                    let sub =
                        cx.subscribe(&editor_state, move |_, state, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                let val = state.read(cx).value().to_string();
                                nb_ref.update(cx, |nb, cx| nb.update_cell_source(&cid, val, cx));
                            }
                        });
                    CellEditorHandle::Code {
                        state: editor_state,
                        _sub: sub,
                    }
                }
                CellType::Markdown => {
                    let textarea_state = cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .auto_grow(2, 24)
                            .default_value(source)
                    });
                    let nb_ref = self.notebook_state.clone();
                    let cid = cell_id.clone();
                    let sub =
                        cx.subscribe(&textarea_state, move |_, state, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                let val = state.read(cx).value().to_string();
                                nb_ref.update(cx, |nb, cx| nb.update_cell_source(&cid, val, cx));
                            }
                        });
                    CellEditorHandle::Markdown {
                        state: textarea_state,
                        _sub: sub,
                    }
                }
            };
            self.editors.insert(cell_id, handle);
        }

        self.synced_structure_version = version;
    }

    fn trigger_save(&self, cx: &mut Context<Self>) {
        let saved = self
            .notebook_state
            .update(cx, |nb, cx| nb.save_active_in_place(cx));
        if !saved {
            save_notebook_as_dialog(self.notebook_state.clone(), cx);
        }
    }

    fn cycle_target_session(&self, cx: &mut Context<Self>) {
        let sessions = self.app_state.read(cx).sessions.clone();
        if sessions.is_empty() {
            return;
        }
        let current_target = self
            .notebook_state
            .read(cx)
            .current_doc()
            .and_then(|d| d.target_account_id.clone().zip(d.target_session.clone()));

        let session_keys: Vec<(String, String)> = sessions
            .iter()
            .map(|s| {
                let key = if s.status == SessionRuntimeStatus::Orphaned {
                    s.endpoint.clone()
                } else {
                    s.name.clone()
                };
                (s.account_id.clone(), key)
            })
            .collect();

        let next_idx = current_target
            .as_ref()
            .and_then(|cur| session_keys.iter().position(|k| k == cur))
            .map(|ix| (ix + 1) % session_keys.len())
            .unwrap_or(0);

        let (acct, sess) = session_keys[next_idx].clone();
        self.notebook_state
            .update(cx, |nb, cx| nb.bind_session(acct, sess, cx));
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let app = self.app_state.read(cx);
        let new_label = app.t("notebook.new").to_owned();
        let open_label = app.t("notebook.open").to_owned();
        let save_label = app.t("notebook.save").to_owned();
        let save_as_label = app.t("notebook.save_as").to_owned();

        let nb = self.notebook_state.read(cx);
        let active_tab = nb.active_tab;
        let tabs: Vec<(String, bool)> =
            nb.tabs.iter().map(|t| (t.title.clone(), t.dirty)).collect();

        let mut tab_strip = h_flex()
            .id("open-tabs")
            .gap_2()
            .overflow_x_scroll()
            .min_w(px(0.));
        for (ix, (title, dirty)) in tabs.into_iter().enumerate() {
            let is_active = ix == active_tab;
            let nb_sel = self.notebook_state.clone();
            let nb_close = self.notebook_state.clone();
            let display = if dirty { format!("{title} •") } else { title };

            tab_strip = tab_strip.child(
                h_flex()
                    .id(("nb-tab", ix))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded(px(9.0))
                    .bg(if is_active {
                        theme.accent
                    } else {
                        theme.secondary
                    })
                    .hover(|s| s.bg(theme.muted))
                    .child(icon("file-code").text_color(if is_active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }))
                    .on_click(move |_, _, cx| {
                        nb_sel.update(cx, |nb, cx| nb.select_tab(ix, cx));
                    })
                    .child(
                        div()
                            .max_w(px(220.))
                            .truncate()
                            .text_sm()
                            .text_color(if is_active {
                                theme.primary
                            } else {
                                theme.foreground
                            })
                            .child(display),
                    )
                    .child(
                        div()
                            .id(("nb-tab-close", ix))
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .hover(|s| s.text_color(theme.danger))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                nb_close.update(cx, |nb, cx| nb.close_tab(ix, cx));
                            })
                            .child(icon("x")),
                    ),
            );
        }

        let nb_new = self.notebook_state.clone();
        let nb_open = self.notebook_state.clone();
        let nb_save_as = self.notebook_state.clone();

        h_flex()
            .w_full()
            .px_3()
            .py_2()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_2()
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border)
            .child(tab_strip.flex_1().min_w(px(126.)))
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("nb-new-btn")
                            .ghost()
                            .icon(crate::views::style::icon("plus"))
                            .tooltip(new_label)
                            .on_click(move |_, _, cx| {
                                nb_new.update(cx, |nb, cx| nb.new_notebook(cx));
                            }),
                    )
                    .child(
                        Button::new("nb-open-btn")
                            .ghost()
                            .icon(crate::views::style::icon("folder-open"))
                            .tooltip(open_label)
                            .on_click(move |_, _, cx| {
                                open_notebook_file_dialog(nb_open.clone(), cx);
                            }),
                    )
                    .child(
                        Button::new("nb-save-btn")
                            .icon(icon("save"))
                            .label(save_label)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.trigger_save(cx);
                            })),
                    )
                    .child(
                        Button::new("nb-save-as-btn")
                            .ghost()
                            .icon(crate::views::style::icon("copy"))
                            .tooltip(save_as_label)
                            .on_click(move |_, _, cx| {
                                save_notebook_as_dialog(nb_save_as.clone(), cx);
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let app = self.app_state.read(cx);
        let run_all_label = app.t("notebook.run_all").to_owned();
        let interrupt_label = app.t("notebook.interrupt").to_owned();
        let add_code_label = app.t("notebook.add_code").to_owned();
        let add_md_label = app.t("notebook.add_markdown").to_owned();
        let clear_label = app.t("notebook.clear_outputs").to_owned();
        let no_session_label = app.t("notebook.no_session_short").to_owned();
        let sessions = app.sessions.clone();

        let nb = self.notebook_state.read(cx);
        let has_running = nb.current_doc().is_some_and(|d| d.has_running_cell());
        let resolved_target = nb.current_doc().and_then(|d| nb.resolve_tab_target(d, cx));
        let kernel_state = resolved_target
            .as_ref()
            .and_then(|key| nb.kernel_states.get(key).copied());

        let target_label = match &resolved_target {
            Some((acct_id, sess_key)) => {
                if let Some(info) = sessions.iter().find(|s| {
                    &s.account_id == acct_id && (&s.name == sess_key || &s.endpoint == sess_key)
                }) {
                    format!(
                        "{} · {} ({})",
                        info.name,
                        info.accelerator.display_label(),
                        info.account_label
                    )
                } else {
                    sess_key.clone()
                }
            }
            None => no_session_label,
        };

        let status_dot = match kernel_state {
            Some(KernelExecutionState::Busy) => theme.warning,
            Some(KernelExecutionState::Idle) => theme.success,
            Some(KernelExecutionState::Starting) => theme.info,
            Some(KernelExecutionState::Disconnected) | None => {
                if resolved_target.is_some() {
                    theme.success
                } else {
                    theme.muted_foreground
                }
            }
        };

        let state_launch = self.app_state.clone();
        let nb_run_all = self.notebook_state.clone();
        let nb_interrupt = self.notebook_state.clone();
        let nb_add_code = self.notebook_state.clone();
        let nb_add_md = self.notebook_state.clone();
        let nb_clear = self.notebook_state.clone();

        h_flex()
            .w_full()
            .px_3()
            .py_2()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_2()
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("nb-run-all")
                            .primary()
                            .icon(crate::views::style::icon("play"))
                            .label(run_all_label)
                            .disabled(resolved_target.is_none() || has_running)
                            .on_click(move |_, _, cx| {
                                nb_run_all.update(cx, |nb, cx| nb.run_all_cells(cx));
                            }),
                    )
                    .child(
                        Button::new("nb-interrupt")
                            .danger()
                            .ghost()
                            .icon(crate::views::style::icon("square"))
                            .tooltip(interrupt_label)
                            .disabled(!has_running)
                            .on_click(move |_, _, cx| {
                                nb_interrupt.update(cx, |nb, cx| nb.interrupt_active(cx));
                            }),
                    )
                    .child(
                        Button::new("nb-add-code")
                            .ghost()
                            .label(add_code_label)
                            .on_click(move |_, _, cx| {
                                nb_add_code.update(cx, |nb, cx| {
                                    let idx =
                                        nb.current_doc().map(|d| d.selected_cell + 1).unwrap_or(0);
                                    nb.insert_cell(idx, CellType::Code, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("nb-add-md")
                            .ghost()
                            .label(add_md_label)
                            .on_click(move |_, _, cx| {
                                nb_add_md.update(cx, |nb, cx| {
                                    let idx =
                                        nb.current_doc().map(|d| d.selected_cell + 1).unwrap_or(0);
                                    nb.insert_cell(idx, CellType::Markdown, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("nb-clear-all")
                            .ghost()
                            .icon(crate::views::style::icon("delete"))
                            .tooltip(clear_label)
                            .on_click(move |_, _, cx| {
                                nb_clear.update(cx, |nb, cx| nb.clear_all_outputs(cx));
                            }),
                    ),
            )
            .child(
                h_flex()
                    .id("nb-session-selector")
                    .child(icon("cpu").text_color(status_dot))
                    .max_w_full()
                    .cursor_pointer()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded(px(999.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .hover(|s| s.border_color(theme.primary))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if state_launch.read(cx).sessions.is_empty() {
                            if state_launch.read(cx).accounts.is_empty() {
                                crate::views::modals::open_add_account_dialog(
                                    state_launch.clone(),
                                    window,
                                    cx,
                                );
                            } else {
                                crate::views::modals::open_new_session_dialog(
                                    state_launch.clone(),
                                    window,
                                    cx,
                                );
                            }
                            return;
                        }
                        view.cycle_target_session(cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.foreground)
                            .truncate()
                            .child(target_label),
                    )
                    .child(icon("chevron-right").text_color(theme.muted_foreground)),
            )
            .into_any_element()
    }
}

impl EventEmitter<PanelEvent> for NotebookPanel {}

impl Focusable for NotebookPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for NotebookPanel {
    fn panel_name(&self) -> &'static str {
        NOTEBOOK_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for NotebookPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.app_state.read(cx).t("panel.notebook").to_owned()
    }
}

impl Render for NotebookPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_editors(window, cx);

        let tab_bar = self.render_tab_bar(cx);
        let toolbar = self.render_toolbar(cx);
        let cell_count = self
            .notebook_state
            .read(cx)
            .current_doc()
            .map(|d| d.cells.len())
            .unwrap_or(0);

        let mut cells_col = v_flex().w_full().max_w(px(1120.)).p_4().gap_4();
        for ix in 0..cell_count {
            if let Some(card) = self.render_cell_card(ix, cx) {
                cells_col = cells_col.child(card);
            }
        }

        let theme = cx.theme();
        v_flex()
            .size_full()
            .key_context("NotebookPanel")
            .track_focus(&self.focus_handle)
            .bg(theme.background)
            .on_action(cx.listener(|view, _: &RunCellAndAdvance, _, cx| {
                let idx = view
                    .notebook_state
                    .read(cx)
                    .current_doc()
                    .map(|d| d.selected_cell)
                    .unwrap_or(0);
                view.notebook_state
                    .update(cx, |nb, cx| nb.run_cell(idx, true, cx));
            }))
            .on_action(cx.listener(|view, _: &RunCurrentCell, _, cx| {
                let idx = view
                    .notebook_state
                    .read(cx)
                    .current_doc()
                    .map(|d| d.selected_cell)
                    .unwrap_or(0);
                view.notebook_state
                    .update(cx, |nb, cx| nb.run_cell(idx, false, cx));
            }))
            .on_action(cx.listener(|view, _: &SaveActiveNotebook, _, cx| {
                view.trigger_save(cx);
            }))
            .child(tab_bar)
            .child(toolbar)
            .child(
                div()
                    .id("notebook-cells-scroll")
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .child(cells_col.flex_shrink_0()),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(theme.border)
                    .px_4()
                    .py_2()
                    .gap_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .flex_wrap()
                    .child(icon("keyboard"))
                    .child(self.app_state.read(cx).t("notebook.shortcuts").to_owned())
                    .child(div().flex_1())
                    .child(format!(
                        "{} {}",
                        cell_count,
                        self.app_state.read(cx).t("desk.cells")
                    )),
            )
    }
}
