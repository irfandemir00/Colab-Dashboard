// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Reactive multi-tab notebook state coordinating `.ipynb`/`.py` documents,
//! per-tab session bindings, sequential cell execution, and live streaming
//! output updates from the Python sidecar.
//!
//! This module owns the [`NotebookState`] struct, the execution-stream id
//! counter, session-target resolution, and cross-cutting helpers shared by
//! the domain submodules: `documents` (tabs and persistence), `cells`
//! (structure editing), `execution` (run/interrupt lifecycle), and `events`
//! (sidecar event pump and kernel-output routing).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use colab_core::{CellType, NotebookDocument};
use colab_protocol::KernelExecutionState;
use gpui::{Context, Entity};

use crate::app_state::{AppState, BannerNotice, NoticeLevel};
use crate::bridge::SharedBridge;

mod cells;
mod documents;
mod events;
mod execution;

struct PreparedCellExecution {
    tab_id: String,
    cell_id: String,
    cell_type: CellType,
    code: String,
    target: Option<(String, String)>,
}

static STREAM_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_stream_id() -> String {
    let seq = STREAM_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("exec-{seq}")
}

/// Reactive state entity owning all open notebook tabs and live kernel streams.
pub struct NotebookState {
    app_state: Entity<AppState>,
    bridge: SharedBridge,
    /// Open notebook documents displayed as tabs in [`crate::views::notebook::NotebookPanel`].
    pub tabs: Vec<NotebookDocument>,
    /// Index of the currently active notebook tab.
    pub active_tab: usize,
    /// Latest known kernel execution state keyed by `(account_id, session)`.
    pub kernel_states: HashMap<(String, String), KernelExecutionState>,
    /// Monotonic counter incremented on structural changes (tab/cell add/remove/reorder/load)
    /// so UI editor entities reconcile cleanly without losing focus while typing.
    pub structure_version: u64,
    /// Whether the background sidecar event pump task has been spawned.
    event_pump_started: bool,
}

impl NotebookState {
    /// Initializes the notebook store with one starter untitled tab and starts
    /// listening for live sidecar streaming events.
    pub fn new(app_state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let bridge = Arc::clone(&app_state.read(cx).bridge);
        let mut state = Self {
            app_state,
            bridge,
            tabs: vec![NotebookDocument::new_empty("Untitled-1.ipynb")],
            active_tab: 0,
            kernel_states: HashMap::new(),
            structure_version: 1,
            event_pump_started: false,
        };
        state.ensure_event_pump(cx);
        state
    }

    /// Returns a reference to the currently active [`NotebookDocument`].
    pub fn current_doc(&self) -> Option<&NotebookDocument> {
        self.tabs.get(self.active_tab)
    }

    /// Returns a mutable reference to the currently active [`NotebookDocument`].
    pub fn current_doc_mut(&mut self) -> Option<&mut NotebookDocument> {
        self.tabs.get_mut(self.active_tab)
    }

    /// Returns the resolved `(account_id, session_identifier)` for a document,
    /// falling back to the globally selected or first active session if unbound.
    pub fn resolve_tab_target(
        &self,
        doc: &NotebookDocument,
        cx: &gpui::App,
    ) -> Option<(String, String)> {
        if let (Some(acct), Some(sess)) = (&doc.target_account_id, &doc.target_session) {
            return Some((acct.clone(), sess.clone()));
        }
        let app = self.app_state.read(cx);
        let fallback = app.selected_session().or_else(|| app.sessions.first())?;
        let session_key = if fallback.status == colab_protocol::SessionRuntimeStatus::Orphaned {
            fallback.endpoint.clone()
        } else {
            fallback.name.clone()
        };
        Some((fallback.account_id.clone(), session_key))
    }

    fn bind_default_session(&self, doc: &mut NotebookDocument, cx: &gpui::App) {
        if let Some((acct, sess)) = self.resolve_tab_target(doc, cx) {
            doc.target_account_id = Some(acct);
            doc.target_session = Some(sess);
        }
    }

    fn bump_structure(&mut self) {
        self.structure_version = self.structure_version.wrapping_add(1);
    }

    fn push_app_activity(&self, level: NoticeLevel, message: String, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| {
            s.push_activity(level, message);
            cx.notify();
        });
    }

    fn set_app_error(&self, message: String, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| {
            s.banner = Some(BannerNotice {
                level: NoticeLevel::Error,
                message: message.clone(),
            });
            s.push_activity(NoticeLevel::Error, message);
            cx.notify();
        });
    }
}
