// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Unit and edge-case tests for `.ipynb` v4 serialization, `.py` script loading,
//! `\r` progress bar normalization, ANSI SGR parsing, and base64 decoding.

use std::collections::BTreeMap;

use colab_core::{
    AnsiColor, CellOutput, CellType, CoreError, NotebookCell, NotebookDocument, StreamKind,
    apply_carriage_returns, decode_base64, load_ipynb_str, load_notebook_file, parse_ansi_segments,
    parse_python_script, save_ipynb_str, save_notebook_file, strip_ansi_codes,
};
use colab_protocol::{KernelOutputEvent, KernelOutputKind};
use serde_json::json;

#[test]
fn ipynb_v4_roundtrip_preserves_cells_and_outputs() -> Result<(), Box<dyn std::error::Error>> {
    let mut doc = NotebookDocument::new_empty("notebook.ipynb");
    doc.cells.clear();

    doc.cells
        .push(NotebookCell::new_markdown("# Title\n\nExperiment notes."));

    let mut code = NotebookCell::new_code("import math\nmath.sqrt(144)");
    code.execution_count = Some(7);
    code.outputs.push(CellOutput::Stream {
        name: StreamKind::Stdout,
        text: "hello\nworld\n".to_owned(),
    });
    let mut mime = BTreeMap::new();
    mime.insert("image/png".to_owned(), json!("iVBORw0KGgo="));
    mime.insert("text/plain".to_owned(), json!("<Figure 640x480>"));
    code.outputs.push(CellOutput::DisplayData {
        data: mime,
        metadata: json!({}),
    });
    code.outputs.push(CellOutput::Error {
        ename: "ValueError".to_owned(),
        evalue: "bad value".to_owned(),
        traceback: vec!["\x1b[31mValueError\x1b[0m: bad value".to_owned()],
    });
    doc.cells.push(code);

    let serialized = save_ipynb_str(&doc)?;
    let reloaded = load_ipynb_str(&serialized, "notebook.ipynb")?;

    assert_eq!(reloaded.nbformat, 4);
    assert_eq!(reloaded.cells.len(), 2);
    assert_eq!(reloaded.cells[0].cell_type, CellType::Markdown);
    assert_eq!(reloaded.cells[0].source, "# Title\n\nExperiment notes.");
    assert_eq!(reloaded.cells[1].cell_type, CellType::Code);
    assert_eq!(reloaded.cells[1].execution_count, Some(7));
    assert_eq!(reloaded.cells[1].outputs.len(), 3);
    assert!(matches!(
        &reloaded.cells[1].outputs[0],
        CellOutput::Stream {
            name: StreamKind::Stdout,
            text
        } if text == "hello\nworld\n"
    ));
    Ok(())
}

#[test]
fn ipynb_roundtrip_preserves_markdown_attachments() -> Result<(), Box<dyn std::error::Error>> {
    let attachments = json!({
        "figure.png": {"image/png": ["iVBORw0K", "Ggo="]},
        "diagram.svg": {"image/svg+xml": "<svg xmlns=\"http://www.w3.org/2000/svg\"/>"}
    });
    let original = json!({
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": {},
        "cells": [
            {
                "id": "attached",
                "cell_type": "markdown",
                "metadata": {"tags": ["notes"]},
                "source": ["![Figure](attachment:figure.png)\n", "![Diagram](attachment:diagram.svg)"],
                "attachments": attachments
            },
            {"id": "empty", "cell_type": "markdown", "metadata": {}, "source": "", "attachments": {}},
            {"id": "plain", "cell_type": "markdown", "metadata": {}, "source": "# Plain"}
        ]
    });
    let mut doc = load_ipynb_str(&original.to_string(), "attachments.ipynb")?;
    doc.cells[0].source.push_str("\nEdited text");

    let saved: serde_json::Value = serde_json::from_str(&save_ipynb_str(&doc)?)?;
    assert_eq!(saved["cells"][0]["attachments"], attachments);
    assert_eq!(
        saved["cells"][0]["metadata"],
        original["cells"][0]["metadata"]
    );
    assert_eq!(saved["cells"][1]["attachments"], json!({}));
    assert!(saved["cells"][2].get("attachments").is_none());
    let reloaded = load_ipynb_str(&saved.to_string(), "attachments.ipynb")?;
    assert_eq!(reloaded.cells[0].source, doc.cells[0].source);
    assert_eq!(reloaded.cells[0].id, "attached");
    Ok(())
}

#[test]
fn ipynb_serializes_execution_count_only_for_code_cells() -> Result<(), Box<dyn std::error::Error>>
{
    let original = json!({
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": {},
        "cells": [
            {"id": "unrun", "cell_type": "code", "metadata": {}, "source": "x = 1", "execution_count": null, "outputs": []},
            {"id": "run", "cell_type": "code", "metadata": {}, "source": "x", "execution_count": 7, "outputs": []},
            {"id": "legacy", "cell_type": "code", "metadata": {}, "source": "pass", "outputs": []},
            {"id": "notes", "cell_type": "markdown", "metadata": {}, "source": "# Notes"}
        ]
    });
    let mut doc = load_ipynb_str(&original.to_string(), "counts.ipynb")?;
    let saved: serde_json::Value = serde_json::from_str(&save_ipynb_str(&doc)?)?;
    assert_eq!(
        saved["cells"][0].get("execution_count"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(saved["cells"][1]["execution_count"], json!(7));
    assert_eq!(
        saved["cells"][2].get("execution_count"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(saved["cells"][0]["outputs"], json!([]));
    assert!(saved["cells"][0].get("attachments").is_none());
    assert!(saved["cells"][3].get("execution_count").is_none());
    assert!(saved["cells"][3].get("outputs").is_none());

    doc.clear_all_outputs();
    let cleared: serde_json::Value = serde_json::from_str(&save_ipynb_str(&doc)?)?;
    assert_eq!(
        cleared["cells"][1].get("execution_count"),
        Some(&serde_json::Value::Null)
    );
    Ok(())
}

#[test]
fn ipynb_file_save_preserves_attachments_and_null_execution_count()
-> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::temp_dir().join(format!(
        "colab-notebook-roundtrip-{}.ipynb",
        std::process::id()
    ));
    let original = json!({
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": {},
        "cells": [
            {
                "id": "notes",
                "cell_type": "markdown",
                "metadata": {},
                "source": "![Figure](attachment:figure.png)",
                "attachments": {"figure.png": {"image/png": "iVBORw0KGgo="}}
            },
            {
                "id": "code",
                "cell_type": "code",
                "metadata": {},
                "source": "print(1)",
                "execution_count": null,
                "outputs": []
            }
        ]
    });
    std::fs::write(&path, original.to_string())?;
    let result = (|| -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let doc = load_notebook_file(&path)?;
        save_notebook_file(&doc, &path)?;
        Ok(serde_json::from_str(&std::fs::read_to_string(&path)?)?)
    })();
    std::fs::remove_file(&path)?;
    let saved = result?;
    assert_eq!(
        saved["cells"][0]["attachments"],
        original["cells"][0]["attachments"]
    );
    assert_eq!(
        saved["cells"][1].get("execution_count"),
        Some(&serde_json::Value::Null)
    );
    Ok(())
}

#[test]
fn rejects_unsupported_nbformat_version_and_malformed_json() {
    let v3 = r#"{"cells":[],"metadata":{},"nbformat":3,"nbformat_minor":0}"#;
    assert!(matches!(
        load_ipynb_str(v3, "old.ipynb"),
        Err(CoreError::NotebookFormat { .. })
    ));
    assert!(matches!(
        load_ipynb_str("{not json", "bad.ipynb"),
        Err(CoreError::NotebookFormat { .. })
    ));
}

#[test]
fn python_script_parses_single_and_percent_cells() {
    let plain = parse_python_script("x = 1\nprint(x)", "script.py");
    assert_eq!(plain.cells.len(), 1);
    assert_eq!(plain.cells[0].cell_type, CellType::Code);
    assert_eq!(plain.cells[0].source, "x = 1\nprint(x)");

    let percent = "# %% [markdown]\n# # Heading\n# %% \na = 10\nprint(a)\n";
    let parsed = parse_python_script(percent, "cells.py");
    assert_eq!(parsed.cells.len(), 2);
    assert_eq!(parsed.cells[0].cell_type, CellType::Markdown);
    assert_eq!(parsed.cells[0].source, "# Heading");
    assert_eq!(parsed.cells[1].cell_type, CellType::Code);
    assert_eq!(parsed.cells[1].source, "a = 10\nprint(a)");
}

#[test]
fn carriage_return_normalization_handles_tqdm_updates() {
    let raw = "0%|          | 0/10\r50%|#####     | 5/10\r100%|##########| 10/10\nDone\r\n";
    assert_eq!(
        apply_carriage_returns(raw),
        "100%|##########| 10/10\nDone\n"
    );
}

#[test]
fn cell_output_streaming_merges_streams_and_handles_clear_wait() {
    let mut cell = NotebookCell::new_code("print('a')");
    let cell_id = cell.id.clone();

    let mk_stream = |kind: KernelOutputKind, text: &str| KernelOutputEvent {
        stream_id: "s1".to_owned(),
        cell_id: cell_id.clone(),
        account_id: "a1".to_owned(),
        session: "t4".to_owned(),
        kind,
        text: Some(text.to_owned()),
        data: BTreeMap::new(),
        metadata: None,
        execution_count: None,
        ename: None,
        evalue: None,
        traceback: Vec::new(),
        wait: false,
    };

    cell.apply_kernel_output(&mk_stream(KernelOutputKind::Stderr, "10%"));
    cell.apply_kernel_output(&mk_stream(KernelOutputKind::Stderr, "\r100%"));
    assert_eq!(cell.outputs.len(), 1);
    assert_eq!(
        cell.outputs[0],
        CellOutput::Stream {
            name: StreamKind::Stderr,
            text: "100%".to_owned()
        }
    );

    // clear_output(wait=True) retains existing output until the next output arrives.
    let clear_wait = KernelOutputEvent {
        stream_id: "s1".to_owned(),
        cell_id: cell.id.clone(),
        account_id: "a1".to_owned(),
        session: "t4".to_owned(),
        kind: KernelOutputKind::ClearOutput,
        text: None,
        data: BTreeMap::new(),
        metadata: None,
        execution_count: None,
        ename: None,
        evalue: None,
        traceback: Vec::new(),
        wait: true,
    };
    cell.apply_kernel_output(&clear_wait);
    assert_eq!(cell.outputs.len(), 1);

    cell.apply_kernel_output(&mk_stream(KernelOutputKind::Stdout, "fresh"));
    assert_eq!(cell.outputs.len(), 1);
    assert_eq!(
        cell.outputs[0],
        CellOutput::Stream {
            name: StreamKind::Stdout,
            text: "fresh".to_owned()
        }
    );
}

#[test]
fn ansi_parser_extracts_colors_and_strips_non_sgr() {
    let input = "ok \x1b[1;31mERROR\x1b[0m \x1b[2Kdone";
    let segments = parse_ansi_segments(input);
    assert_eq!(segments.len(), 3);
    assert_eq!(segments[0].text, "ok ");
    assert_eq!(segments[0].fg, None);
    assert_eq!(segments[1].text, "ERROR");
    assert_eq!(segments[1].fg, Some(AnsiColor::Red));
    assert!(segments[1].bold);
    assert_eq!(segments[2].text, " done");
    assert_eq!(strip_ansi_codes(input), "ok ERROR done");
}

#[test]
fn base64_decoder_handles_whitespace_padding_and_errors() -> Result<(), Box<dyn std::error::Error>>
{
    assert_eq!(decode_base64("")?, Vec::<u8>::new());
    assert_eq!(decode_base64("SGVs\nbG8h")?, b"Hello!");
    assert_eq!(decode_base64("YQ==")?, b"a");
    assert_eq!(decode_base64("YWI=")?, b"ab");
    assert!(matches!(
        decode_base64("abc"),
        Err(CoreError::InvalidBase64 { .. })
    ));
    assert!(matches!(
        decode_base64("!!!!"),
        Err(CoreError::InvalidBase64 { .. })
    ));
    Ok(())
}
