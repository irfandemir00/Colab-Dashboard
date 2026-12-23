// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Jupyter Notebook v4 (`.ipynb`) parser/serializer and local `.py` script importer.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::CoreError;
use crate::notebook::model::{
    CellOutput, CellType, NotebookCell, NotebookDocument, StreamKind, default_notebook_metadata,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum MultilineText {
    Single(String),
    Lines(Vec<String>),
}

impl MultilineText {
    fn into_string(self) -> String {
        match self {
            Self::Single(s) => s,
            Self::Lines(lines) => lines.concat(),
        }
    }
}

fn split_nbformat_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = text
        .split_inclusive('\n')
        .map(std::borrow::ToOwned::to_owned)
        .collect();
    if lines.is_empty() {
        lines.push(text.to_owned());
    }
    lines
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RawNotebook {
    #[serde(default)]
    cells: Vec<RawCell>,
    #[serde(default = "default_notebook_metadata")]
    metadata: Value,
    #[serde(default = "default_nbformat")]
    nbformat: u32,
    #[serde(default = "default_nbformat_minor")]
    nbformat_minor: u32,
}

const fn default_nbformat() -> u32 {
    4
}

const fn default_nbformat_minor() -> u32 {
    5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RawCell {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    cell_type: String,
    #[serde(default = "empty_multiline")]
    source: MultilineText,
    #[serde(default = "empty_object")]
    metadata: Value,
    // None omits the field (Markdown); Some(None) writes null (unexecuted code).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    execution_count: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outputs: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attachments: Option<Value>,
}

fn empty_multiline() -> MultilineText {
    MultilineText::Lines(Vec::new())
}

fn empty_object() -> Value {
    json!({})
}

/// Parses a Jupyter Notebook v4 (`.ipynb`) JSON string into a [`NotebookDocument`].
///
/// Rejects unsupported major versions (`nbformat != 4`) with [`CoreError::NotebookFormat`].
pub fn load_ipynb_str(
    json_str: &str,
    title: impl Into<String>,
) -> Result<NotebookDocument, CoreError> {
    let raw: RawNotebook =
        serde_json::from_str(json_str).map_err(|err| CoreError::NotebookFormat {
            reason: format!("invalid .ipynb JSON: {err}"),
        })?;

    if raw.nbformat != 4 {
        return Err(CoreError::NotebookFormat {
            reason: format!(
                "unsupported nbformat major version {}; expected version 4",
                raw.nbformat
            ),
        });
    }

    let mut cells = Vec::with_capacity(raw.cells.len());
    for raw_cell in raw.cells {
        let source = raw_cell.source.into_string();
        let cell_type = match raw_cell.cell_type.as_str() {
            "markdown" => CellType::Markdown,
            _ => CellType::Code,
        };
        let mut cell = match cell_type {
            CellType::Code => NotebookCell::new_code(source),
            CellType::Markdown => NotebookCell::new_markdown(source),
        };
        if let Some(id) = raw_cell.id
            && !id.trim().is_empty()
        {
            cell.id = id;
        }
        cell.metadata = raw_cell.metadata;
        if cell_type == CellType::Code {
            cell.execution_count = raw_cell.execution_count.flatten();
            if let Some(raw_outputs) = raw_cell.outputs {
                for raw_out in raw_outputs {
                    if let Some(parsed) = parse_raw_output(&raw_out) {
                        cell.outputs.push(parsed);
                    }
                }
            }
        } else {
            cell.attachments = raw_cell.attachments;
        }
        cells.push(cell);
    }

    if cells.is_empty() {
        cells.push(NotebookCell::new_code(""));
    }

    Ok(NotebookDocument {
        id: NotebookDocument::new_empty("").id,
        title: title.into(),
        file_path: None,
        dirty: false,
        target_account_id: None,
        target_session: None,
        cells,
        selected_cell: 0,
        metadata: raw.metadata,
        nbformat: 4,
        nbformat_minor: raw.nbformat_minor.max(5),
    })
}

/// Serializes a [`NotebookDocument`] into a formatted Jupyter Notebook v4 JSON string.
pub fn save_ipynb_str(doc: &NotebookDocument) -> Result<String, CoreError> {
    let raw_cells: Vec<RawCell> = doc
        .cells
        .iter()
        .map(|cell| {
            let (execution_count, outputs, attachments) = match cell.cell_type {
                CellType::Code => (
                    Some(cell.execution_count),
                    Some(cell.outputs.iter().map(serialize_output).collect()),
                    None,
                ),
                CellType::Markdown => (None, None, cell.attachments.clone()),
            };
            RawCell {
                id: Some(cell.id.clone()),
                cell_type: cell.cell_type.as_nbformat().to_owned(),
                source: MultilineText::Lines(split_nbformat_lines(&cell.source)),
                metadata: cell.metadata.clone(),
                execution_count,
                outputs,
                attachments,
            }
        })
        .collect();

    let raw = RawNotebook {
        cells: raw_cells,
        metadata: doc.metadata.clone(),
        nbformat: 4,
        nbformat_minor: doc.nbformat_minor.max(5),
    };

    serde_json::to_string_pretty(&raw).map_err(|err| CoreError::NotebookFormat {
        reason: format!("failed to serialize .ipynb: {err}"),
    })
}

/// Converts a local Python script (`.py`) into a [`NotebookDocument`].
///
/// If the script contains `# %%` cell delimiter lines (including `# %% [markdown]`),
/// it is split into multiple corresponding cells; otherwise it loads as a single
/// executable Python cell.
pub fn parse_python_script(content: &str, title: impl Into<String>) -> NotebookDocument {
    let mut cells: Vec<NotebookCell> = Vec::new();
    let mut current_type = CellType::Code;
    let mut current_lines: Vec<&str> = Vec::new();
    let mut saw_marker = false;

    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("# %%") {
            if saw_marker || !current_lines.is_empty() {
                let text = current_lines.join("\n");
                if !text.trim().is_empty() || saw_marker {
                    cells.push(make_script_cell(current_type, text));
                }
            }
            saw_marker = true;
            current_lines.clear();
            let header = trimmed.trim_start_matches("# %%").trim().to_lowercase();
            current_type = if header.starts_with("[markdown]") {
                CellType::Markdown
            } else {
                CellType::Code
            };
        } else {
            current_lines.push(line);
        }
    }

    if !current_lines.is_empty() || cells.is_empty() {
        cells.push(make_script_cell(current_type, current_lines.join("\n")));
    }

    let mut doc = NotebookDocument::new_empty(title);
    doc.cells = cells;
    doc.selected_cell = 0;
    doc.dirty = false;
    doc
}

/// Loads either a `.ipynb` notebook or a `.py` script from disk.
pub fn load_notebook_file(path: &Path) -> Result<NotebookDocument, CoreError> {
    let content = fs::read_to_string(path)?;
    let title = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Untitled.ipynb")
        .to_owned();

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);

    let mut doc = match ext.as_deref() {
        Some("py") => parse_python_script(&content, title),
        _ => load_ipynb_str(&content, title)?,
    };
    doc.file_path = Some(path.to_path_buf());
    doc.dirty = false;
    Ok(doc)
}

/// Saves a [`NotebookDocument`] to disk as `.ipynb` (or `.py` if the target
/// extension is explicitly `.py`).
pub fn save_notebook_file(doc: &NotebookDocument, path: &Path) -> Result<(), CoreError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);

    let serialized = if ext.as_deref() == Some("py") {
        serialize_as_python_script(doc)
    } else {
        save_ipynb_str(doc)?
    };

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serialized)?;
    Ok(())
}

fn serialize_as_python_script(doc: &NotebookDocument) -> String {
    if doc.cells.len() == 1 && doc.cells[0].cell_type == CellType::Code {
        return doc.cells[0].source.clone();
    }
    let mut parts = Vec::with_capacity(doc.cells.len());
    for cell in &doc.cells {
        match cell.cell_type {
            CellType::Code => {
                parts.push(format!("# %%\n{}", cell.source));
            }
            CellType::Markdown => {
                let commented: Vec<String> =
                    cell.source.lines().map(|l| format!("# {l}")).collect();
                parts.push(format!("# %% [markdown]\n{}", commented.join("\n")));
            }
        }
    }
    parts.join("\n\n")
}

fn make_script_cell(cell_type: CellType, raw: String) -> NotebookCell {
    match cell_type {
        CellType::Code => NotebookCell::new_code(raw),
        CellType::Markdown => {
            let uncommented: Vec<&str> = raw
                .lines()
                .map(|line| {
                    line.strip_prefix("# ")
                        .or_else(|| line.strip_prefix('#'))
                        .unwrap_or(line)
                })
                .collect();
            NotebookCell::new_markdown(uncommented.join("\n"))
        }
    }
}

fn parse_raw_output(val: &Value) -> Option<CellOutput> {
    let out_type = val.get("output_type")?.as_str()?;
    match out_type {
        "stream" => {
            let name = match val.get("name").and_then(Value::as_str) {
                Some("stderr") => StreamKind::Stderr,
                _ => StreamKind::Stdout,
            };
            let text = value_to_multiline_string(val.get("text")?);
            Some(CellOutput::Stream { name, text })
        }
        "display_data" => {
            let data = parse_mime_bundle(val.get("data"));
            let metadata = val.get("metadata").cloned().unwrap_or_else(|| json!({}));
            Some(CellOutput::DisplayData { data, metadata })
        }
        "execute_result" => {
            let execution_count = val
                .get("execution_count")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());
            let data = parse_mime_bundle(val.get("data"));
            let metadata = val.get("metadata").cloned().unwrap_or_else(|| json!({}));
            Some(CellOutput::ExecuteResult {
                execution_count,
                data,
                metadata,
            })
        }
        "error" => {
            let ename = val
                .get("ename")
                .and_then(Value::as_str)
                .unwrap_or("Error")
                .to_owned();
            let evalue = val
                .get("evalue")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let traceback = val
                .get("traceback")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| item.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            Some(CellOutput::Error {
                ename,
                evalue,
                traceback,
            })
        }
        _ => None,
    }
}

fn serialize_output(output: &CellOutput) -> Value {
    match output {
        CellOutput::Stream { name, text } => json!({
            "output_type": "stream",
            "name": name.as_str(),
            "text": split_nbformat_lines(text),
        }),
        CellOutput::DisplayData { data, metadata } => json!({
            "output_type": "display_data",
            "data": serialize_mime_bundle(data),
            "metadata": metadata,
        }),
        CellOutput::ExecuteResult {
            execution_count,
            data,
            metadata,
        } => json!({
            "output_type": "execute_result",
            "execution_count": execution_count,
            "data": serialize_mime_bundle(data),
            "metadata": metadata,
        }),
        CellOutput::Error {
            ename,
            evalue,
            traceback,
        } => json!({
            "output_type": "error",
            "ename": ename,
            "evalue": evalue,
            "traceback": traceback,
        }),
    }
}

fn parse_mime_bundle(raw: Option<&Value>) -> BTreeMap<String, Value> {
    let Some(obj) = raw.and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    let mut bundle = BTreeMap::new();
    for (mime, val) in obj {
        if let Some(arr) = val.as_array()
            && arr.iter().all(Value::is_string)
        {
            let joined: String = arr.iter().filter_map(Value::as_str).collect();
            bundle.insert(mime.clone(), Value::String(joined));
        } else {
            bundle.insert(mime.clone(), val.clone());
        }
    }
    bundle
}

fn serialize_mime_bundle(bundle: &BTreeMap<String, Value>) -> Value {
    let mut map = serde_json::Map::new();
    for (mime, val) in bundle {
        if let Some(text) = val.as_str()
            && mime.starts_with("text/")
        {
            map.insert(mime.clone(), json!(split_nbformat_lines(text)));
        } else {
            map.insert(mime.clone(), val.clone());
        }
    }
    Value::Object(map)
}

fn value_to_multiline_string(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
        other => other.to_string(),
    }
}
