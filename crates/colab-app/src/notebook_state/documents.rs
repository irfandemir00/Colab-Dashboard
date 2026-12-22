// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Notebook tab lifecycle: creation, opening, saving, selection, closing,
//! and binding a tab to a Colab `(account_id, session)` kernel target.

use std::path::PathBuf;
use std::sync::Arc;

use colab_core::{NotebookDocument, load_notebook_file, save_notebook_file};
use gpui::Context;

use super::NotebookState;
use crate::app_state::{BannerNotice, NoticeLevel};
use crate::bridge::call_kernel_attach;

impl NotebookState {
    /// Creates and activates a new untitled notebook tab.
    pub fn new_notebook(&mut self, cx: &mut Context<Self>) {
        let next_num = self.tabs.len() + 1;
        let mut doc = NotebookDocument::new_empty(format!("Untitled-{next_num}.ipynb"));
        self.bind_default_session(&mut doc, cx);
        self.tabs.push(doc);
        self.active_tab = self.tabs.len() - 1;
        self.bump_structure();
        cx.notify();
    }

    /// Opens a local `.ipynb` or `.py` file into a new tab (or activates it if already open).
    pub fn open_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(existing_idx) = self
            .tabs
            .iter()
            .position(|tab| tab.file_path.as_deref() == Some(path.as_path()))
        {
            self.active_tab = existing_idx;
            self.bump_structure();
            cx.notify();
            return;
        }

        match load_notebook_file(&path) {
            Ok(mut doc) => {
                self.bind_default_session(&mut doc, cx);
                let title = doc.title.clone();
                self.tabs.push(doc);
                self.active_tab = self.tabs.len() - 1;
                self.bump_structure();
                self.push_app_activity(
                    NoticeLevel::Success,
                    format!("Opened notebook '{title}'"),
                    cx,
                );
            }
            Err(err) => {
                let msg = format!("Failed to open '{}': {err}", path.display());
                self.set_app_error(msg, cx);
            }
        }
        cx.notify();
    }

    /// Saves the active notebook to its existing path, or returns `false` if a
    /// Save-As path prompt is needed.
    pub fn save_active_in_place(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.current_doc().and_then(|doc| doc.file_path.clone()) else {
            return false;
        };
        self.save_active_to_path(path, cx);
        true
    }

    /// Saves the active notebook to `path` (supports `.ipynb` and `.py`).
    pub fn save_active_to_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(doc) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        match save_notebook_file(doc, &path) {
            Ok(()) => {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    doc.title = name.to_owned();
                }
                doc.file_path = Some(path.clone());
                doc.dirty = false;
                let msg = format!("Saved '{}'", path.display());
                self.push_app_activity(NoticeLevel::Success, msg.clone(), cx);
                self.app_state.update(cx, |s, cx| {
                    s.banner = Some(BannerNotice {
                        level: NoticeLevel::Success,
                        message: msg,
                    });
                    cx.notify();
                });
            }
            Err(err) => {
                self.set_app_error(format!("Save failed: {err}"), cx);
            }
        }
        cx.notify();
    }

    /// Switches to the specified notebook tab index.
    pub fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.tabs.len() && self.active_tab != index {
            self.active_tab = index;
            self.bump_structure();
            cx.notify();
        }
    }

    /// Closes a notebook tab, keeping at least one open untitled tab.
    pub fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.tabs[0] = NotebookDocument::new_empty("Untitled-1.ipynb");
            self.active_tab = 0;
        } else {
            self.tabs.remove(index);
            if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
        }
        self.bump_structure();
        cx.notify();
    }

    /// Assigns a target `(account_id, session)` binding to the active notebook tab
    /// and pre-warms the persistent kernel WebSocket connection in the background.
    pub fn bind_session(&mut self, account_id: String, session: String, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut() {
            doc.target_account_id = Some(account_id.clone());
            doc.target_session = Some(session.clone());
        }
        self.ensure_event_pump(cx);
        let shared_bridge = Arc::clone(&self.bridge);
        cx.spawn(async move |_, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move { call_kernel_attach(&shared_bridge, account_id, session) })
                .await;
        })
        .detach();
        cx.notify();
    }
}
