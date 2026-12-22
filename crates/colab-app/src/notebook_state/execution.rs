// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Cell execution lifecycle: single-cell and run-all dispatch, kernel
//! interrupt, and applying synchronous execution replies to cell state.
//! Live streamed output arrives separately through the `events` submodule.

use std::sync::Arc;

use colab_core::{CellType, NotebookCell, NotebookDocument};
use colab_protocol::{ExecutionReplyStatus, KernelExecuteParams};
use gpui::Context;

use super::{NotebookState, PreparedCellExecution, next_stream_id};
use crate::app_state::NoticeLevel;
use crate::bridge::{call_kernel_execute, call_kernel_interrupt};

impl NotebookState {
    /// Runs a single cell on the active tab's bound Colab session.
    ///
    /// If `advance` is `true` (`Shift+Enter`), moves focus to the next cell or
    /// appends a fresh code cell when executing the last cell.
    pub fn run_cell(&mut self, cell_index: usize, advance: bool, cx: &mut Context<Self>) {
        self.ensure_event_pump(cx);

        let Some(prepared) = self.prepare_cell_execution(cell_index, cx) else {
            return;
        };
        let PreparedCellExecution {
            tab_id,
            cell_id,
            cell_type,
            code,
            target,
        } = prepared;

        if cell_type == CellType::Markdown {
            if let Some(doc) = self.tabs.iter_mut().find(|d| d.id == tab_id) {
                if let Some(cell) = doc.cells.get_mut(cell_index) {
                    cell.markdown_preview = true;
                }
                if advance {
                    Self::advance_selection(doc, cell_index);
                    self.bump_structure();
                }
            }
            cx.notify();
            return;
        }

        let Some((account_id, session)) = target else {
            let msg = self
                .app_state
                .read(cx)
                .t("notebook.no_session_bound")
                .to_owned();
            self.set_app_error(msg, cx);
            return;
        };

        let stream_id = next_stream_id();
        if let Some(doc) = self.tabs.iter_mut().find(|d| d.id == tab_id) {
            if let Some(cell) = doc.cells.get_mut(cell_index) {
                cell.outputs.clear();
                cell.running = true;
                cell.active_stream_id = Some(stream_id.clone());
                cell.pending_clear_on_next_output = false;
                cell.outputs_collapsed = false;
            }
            if advance {
                Self::advance_selection(doc, cell_index);
                self.bump_structure();
            }
        }
        cx.notify();

        let shared_bridge = Arc::clone(&self.bridge);
        let params = KernelExecuteParams {
            account_id: account_id.clone(),
            session: session.clone(),
            stream_id: stream_id.clone(),
            cell_id: cell_id.clone(),
            code,
            timeout_secs: None,
        };

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { call_kernel_execute(&shared_bridge, params) })
                .await;

            let _ = this.update(cx, |state, cx| {
                state.finish_cell_execution(&tab_id, &cell_id, &stream_id, result, cx);
            });
        })
        .detach();
    }

    /// Runs every code cell in the active notebook sequentially from top to bottom.
    pub fn run_all_cells(&mut self, cx: &mut Context<Self>) {
        self.ensure_event_pump(cx);

        let Some(doc) = self.current_doc() else {
            return;
        };
        let tab_id = doc.id.clone();
        let target = self.resolve_tab_target(doc, cx);
        let Some((account_id, session)) = target else {
            let msg = self
                .app_state
                .read(cx)
                .t("notebook.no_session_bound")
                .to_owned();
            self.set_app_error(msg, cx);
            return;
        };

        let queue: Vec<(String, String)> = doc
            .cells
            .iter()
            .filter(|c| c.cell_type == CellType::Code && !c.source.trim().is_empty())
            .map(|c| (c.id.clone(), c.source.clone()))
            .collect();

        if queue.is_empty() {
            return;
        }

        let shared_bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            for (cell_id, code) in queue {
                let stream_id = next_stream_id();
                let updated = this.update(cx, |state, cx| {
                    if let Some(doc) = state.tabs.iter_mut().find(|d| d.id == tab_id)
                        && let Some(cell) = doc.cells.iter_mut().find(|c| c.id == cell_id)
                    {
                        cell.outputs.clear();
                        cell.running = true;
                        cell.active_stream_id = Some(stream_id.clone());
                        cell.pending_clear_on_next_output = false;
                        cx.notify();
                        return true;
                    }
                    false
                });
                if !matches!(updated, Ok(true)) {
                    break;
                }

                let bridge_ref = Arc::clone(&shared_bridge);
                let params = KernelExecuteParams {
                    account_id: account_id.clone(),
                    session: session.clone(),
                    stream_id: stream_id.clone(),
                    cell_id: cell_id.clone(),
                    code,
                    timeout_secs: None,
                };
                let result = cx
                    .background_executor()
                    .spawn(async move { call_kernel_execute(&bridge_ref, params) })
                    .await;

                let should_continue = this
                    .update(cx, |state, cx| {
                        let ok = matches!(
                            &result,
                            Ok(res) if res.status == ExecutionReplyStatus::Ok
                        );
                        state.finish_cell_execution(&tab_id, &cell_id, &stream_id, result, cx);
                        ok
                    })
                    .unwrap_or(false);

                if !should_continue {
                    break;
                }
            }
        })
        .detach();
    }

    /// Sends SIGINT (`kernel.interrupt`) to the active notebook's bound kernel
    /// without killing the VM or losing in-memory Python variables.
    pub fn interrupt_active(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.current_doc() else {
            return;
        };
        let Some((account_id, session)) = self.resolve_tab_target(doc, cx) else {
            let msg = self
                .app_state
                .read(cx)
                .t("notebook.no_session_bound")
                .to_owned();
            self.set_app_error(msg, cx);
            return;
        };

        let shared_bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { call_kernel_interrupt(&shared_bridge, account_id, session) })
                .await;

            let _ = this.update(cx, |state, cx| match result {
                Ok(res) => {
                    state.push_app_activity(
                        NoticeLevel::Warning,
                        format!("Interrupted running cell on '{}'", res.session),
                        cx,
                    );
                }
                Err(err) => {
                    state.set_app_error(format!("Interrupt failed: {}", err.message), cx);
                }
            });
        })
        .detach();
    }

    fn prepare_cell_execution(
        &mut self,
        cell_index: usize,
        cx: &gpui::App,
    ) -> Option<PreparedCellExecution> {
        let doc = self.current_doc()?;
        let cell = doc.cells.get(cell_index)?;
        let target = self.resolve_tab_target(doc, cx);
        Some(PreparedCellExecution {
            tab_id: doc.id.clone(),
            cell_id: cell.id.clone(),
            cell_type: cell.cell_type,
            code: cell.source.clone(),
            target,
        })
    }

    fn advance_selection(doc: &mut NotebookDocument, current_index: usize) {
        if current_index + 1 < doc.cells.len() {
            doc.selected_cell = current_index + 1;
        } else {
            doc.insert_cell(doc.cells.len(), NotebookCell::new_code(""));
        }
    }

    fn finish_cell_execution(
        &mut self,
        tab_id: &str,
        cell_id: &str,
        stream_id: &str,
        result: Result<colab_protocol::KernelExecuteResult, crate::bridge::BridgeCallError>,
        cx: &mut Context<Self>,
    ) {
        let mut notify_payload: Option<(String, u64, Option<String>)> = None;

        if let Some(doc) = self.tabs.iter_mut().find(|d| d.id == tab_id) {
            let session_label = doc
                .target_session
                .clone()
                .unwrap_or_else(|| doc.title.clone());
            if let Some(cell) = doc.cells.iter_mut().find(|c| c.id == cell_id)
                && cell.active_stream_id.as_deref() == Some(stream_id)
            {
                cell.running = false;
                cell.active_stream_id = None;
                match result {
                    Ok(reply) => {
                        if let Some(count) = reply.execution_count {
                            cell.execution_count = Some(count);
                        }
                        cell.last_duration_ms = Some(reply.duration_ms);
                        doc.dirty = true;
                        let err_summary = if reply.status == ExecutionReplyStatus::Error {
                            Some(match (&reply.error_name, &reply.error_value) {
                                (Some(name), Some(val)) => format!("{name}: {val}"),
                                (Some(name), None) => name.clone(),
                                _ => "Execution error".to_owned(),
                            })
                        } else {
                            None
                        };
                        notify_payload = Some((session_label, reply.duration_ms, err_summary));
                    }
                    Err(err) => {
                        let msg = err.message.clone();
                        cell.outputs.push(colab_core::CellOutput::Error {
                            ename: "ExecutionError".to_owned(),
                            evalue: msg.clone(),
                            traceback: vec![msg.clone()],
                        });
                        self.push_app_activity(NoticeLevel::Error, msg.clone(), cx);
                        notify_payload = Some((session_label, 0, Some(msg)));
                    }
                }
            }
        }

        if let Some((session, duration_ms, err_summary)) = notify_payload {
            self.app_state.update(cx, |app, cx| {
                app.notify_cell_finished(&session, duration_ms, err_summary.as_deref(), cx);
            });
        }
        cx.notify();
    }
}
