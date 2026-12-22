// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Unit and edge-case tests for `.ipynb` v4 serialization, `.py` script loading,
//! `\r` progress bar normalization, ANSI SGR parsing, and base64 decoding.

use std::collections::BTreeMap;

use colab_core::{
    AnsiColor, CellOutput, CellType, CoreError, NotebookCell, NotebookDocument, StreamKind,
    apply_carriage_returns, decode_base64, load_ipynb_str, parse_ansi_segments,
    parse_python_script, save_ipynb_str, strip_ansi_codes,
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
