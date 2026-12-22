// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Interactive notebook domain model, Jupyter Notebook v4 (`.ipynb`)
//! serialization, ANSI SGR parsing, and base64 decoding utilities.

pub mod ansi;
pub mod base64;
pub mod ipynb;
pub mod model;

pub use ansi::{AnsiColor, AnsiSegment, parse_ansi_segments, strip_ansi_codes};
pub use base64::decode_base64;
pub use ipynb::{
    load_ipynb_str, load_notebook_file, parse_python_script, save_ipynb_str, save_notebook_file,
};
pub use model::{
    CellOutput, CellType, MAX_STREAM_OUTPUT_LINES, NotebookCell, NotebookDocument, StreamKind,
    apply_carriage_returns,
};
