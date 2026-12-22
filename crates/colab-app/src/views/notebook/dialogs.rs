// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Native OS open/save file picker workflows for `.ipynb` notebooks and `.py` scripts.

use std::path::PathBuf;

use gpui::{App, Entity, PathPromptOptions};

use crate::notebook_state::NotebookState;

/// Opens a native OS file picker to load a `.ipynb` notebook or `.py` script.
pub fn open_notebook_file_dialog(notebook_state: Entity<NotebookState>, cx: &mut App) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Open Jupyter Notebook (.ipynb) or Python Script (.py)".into()),
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = receiver.await
            && let Some(path) = paths.into_iter().next()
        {
            notebook_state.update(cx, |nb, cx| nb.open_file(path, cx));
        }
    })
    .detach();
}

/// Opens a native OS Save-As dialog to persist or export the active notebook.
pub fn save_notebook_as_dialog(notebook_state: Entity<NotebookState>, cx: &mut App) {
    let (default_dir, suggested_name) = {
        let nb = notebook_state.read(cx);
        let doc = nb.current_doc();
        let dir = doc
            .and_then(|d| d.file_path.as_ref())
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let mut name = doc
            .map(|d| d.title.clone())
            .unwrap_or_else(|| "Untitled.ipynb".to_owned());
        if !name.ends_with(".ipynb") && !name.ends_with(".py") {
            name.push_str(".ipynb");
        }
        (dir, name)
    };

    let receiver = cx.prompt_for_new_path(&default_dir, Some(&suggested_name));
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(path))) = receiver.await {
            notebook_state.update(cx, |nb, cx| nb.save_active_to_path(path, cx));
        }
    })
    .detach();
}
