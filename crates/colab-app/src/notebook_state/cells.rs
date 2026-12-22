// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Cell-structure editing on the active notebook: insert, delete, reorder,
//! retype, preview/collapse toggles, and output clearing.

use colab_core::{CellType, NotebookCell};
use gpui::Context;

use super::NotebookState;

impl NotebookState {
    /// Updates a cell's source text in-place when edited in the GPUI editor.
    pub fn update_cell_source(
        &mut self,
        cell_id: &str,
        new_source: String,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.current_doc_mut() else {
            return;
        };
        if let Some(cell) = doc.cells.iter_mut().find(|c| c.id == cell_id)
            && cell.source != new_source
        {
            cell.source = new_source;
            doc.dirty = true;
            cx.notify();
        }
    }

    /// Selects a cell by index within the active notebook.
    pub fn select_cell(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut()
            && index < doc.cells.len()
        {
            doc.selected_cell = index;
            cx.notify();
        }
    }

    /// Inserts a code or Markdown cell at `index` in the active notebook.
    pub fn insert_cell(&mut self, index: usize, cell_type: CellType, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut() {
            let cell = match cell_type {
                CellType::Code => NotebookCell::new_code(""),
                CellType::Markdown => NotebookCell::new_markdown(""),
            };
            doc.insert_cell(index, cell);
            self.bump_structure();
            cx.notify();
        }
    }

    /// Deletes a cell at `index` in the active notebook.
    pub fn delete_cell(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut() {
            doc.delete_cell(index);
            self.bump_structure();
            cx.notify();
        }
    }

    /// Moves a cell up or down by one position in the active notebook.
    pub fn move_cell(&mut self, index: usize, move_up: bool, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut()
            && doc.move_cell(index, move_up).is_some()
        {
            self.bump_structure();
            cx.notify();
        }
    }

    /// Toggles a cell between Code and Markdown types.
    pub fn toggle_cell_type(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut() {
            doc.toggle_cell_type(index);
            self.bump_structure();
            cx.notify();
        }
    }

    /// Toggles Markdown preview/edit mode for a Markdown cell.
    pub fn toggle_markdown_preview(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut()
            && let Some(cell) = doc.cells.get_mut(index)
            && cell.cell_type == CellType::Markdown
        {
            cell.markdown_preview = !cell.markdown_preview;
            cx.notify();
        }
    }

    /// Toggles collapsed state for a cell's output area.
    pub fn toggle_output_collapsed(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut()
            && let Some(cell) = doc.cells.get_mut(index)
        {
            cell.outputs_collapsed = !cell.outputs_collapsed;
            cx.notify();
        }
    }

    /// Clears outputs for a single cell.
    pub fn clear_cell_outputs(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut()
            && let Some(cell) = doc.cells.get_mut(index)
        {
            cell.clear_outputs();
            doc.dirty = true;
            cx.notify();
        }
    }

    /// Clears outputs across all cells in the active notebook.
    pub fn clear_all_outputs(&mut self, cx: &mut Context<Self>) {
        if let Some(doc) = self.current_doc_mut() {
            doc.clear_all_outputs();
            cx.notify();
        }
    }
}
