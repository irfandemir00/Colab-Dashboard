// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Lightweight ANSI SGR escape sequence parser for colored console outputs
//! and Python exception tracebacks.

/// Standard 16-color ANSI foreground palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsiColor {
    /// SGR 30.
    Black,
    /// SGR 31.
    Red,
    /// SGR 32.
    Green,
    /// SGR 33.
    Yellow,
    /// SGR 34.
    Blue,
    /// SGR 35.
    Magenta,
    /// SGR 36.
    Cyan,
    /// SGR 37.
    White,
    /// SGR 90.
    BrightBlack,
    /// SGR 91.
    BrightRed,
    /// SGR 92.
    BrightGreen,
    /// SGR 93.
    BrightYellow,
    /// SGR 94.
    BrightBlue,
    /// SGR 95.
    BrightMagenta,
    /// SGR 96.
    BrightCyan,
    /// SGR 97.
    BrightWhite,
}

/// Contiguous styled text span produced by [`parse_ansi_segments`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsiSegment {
    /// Plain UTF-8 text with escape sequences stripped.
    pub text: String,
    /// Active ANSI foreground color, or `None` for the theme default.
    pub fg: Option<AnsiColor>,
    /// Whether bold styling (SGR 1) is active.
    pub bold: bool,
    /// Whether faint/dim styling (SGR 2) is active.
    pub dim: bool,
}

/// Parses ANSI CSI SGR escape codes (`\x1b[...m`) into styled text segments.
///
/// Non-SGR CSI sequences (such as cursor moves or erase-line codes emitted by
/// terminal libraries) are cleanly stripped without leaking raw escape bytes.
pub fn parse_ansi_segments(input: &str) -> Vec<AnsiSegment> {
    let mut segments: Vec<AnsiSegment> = Vec::new();
    let mut fg: Option<AnsiColor> = None;
    let mut bold = false;
    let mut dim = false;

    let bytes = input.as_bytes();
    let mut i = 0;
    let mut text_start = 0;

    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            if i > text_start {
                push_segment(&mut segments, &input[text_start..i], fg, bold, dim);
            }
            let seq_start = i + 2;
            let mut j = seq_start;
            while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                j += 1;
            }
            if j < bytes.len() {
                let final_byte = bytes[j];
                if final_byte == b'm' {
                    let params = &input[seq_start..j];
                    apply_sgr_params(params, &mut fg, &mut bold, &mut dim);
                }
                i = j + 1;
                text_start = i;
                continue;
            }
            // Unterminated escape at end of input; stop scanning cleanly.
            text_start = bytes.len();
            break;
        }
        i += 1;
    }

    if text_start < bytes.len() {
        push_segment(&mut segments, &input[text_start..], fg, bold, dim);
    }

    segments
}

/// Strips all ANSI CSI escape sequences and returns plain readable text.
pub fn strip_ansi_codes(input: &str) -> String {
    let mut plain = String::with_capacity(input.len());
    for seg in parse_ansi_segments(input) {
        plain.push_str(&seg.text);
    }
    plain
}

fn push_segment(
    segments: &mut Vec<AnsiSegment>,
    slice: &str,
    fg: Option<AnsiColor>,
    bold: bool,
    dim: bool,
) {
    if slice.is_empty() {
        return;
    }
    if let Some(last) = segments.last_mut()
        && last.fg == fg
        && last.bold == bold
        && last.dim == dim
    {
        last.text.push_str(slice);
        return;
    }
    segments.push(AnsiSegment {
        text: slice.to_owned(),
        fg,
        bold,
        dim,
    });
}

fn apply_sgr_params(params: &str, fg: &mut Option<AnsiColor>, bold: &mut bool, dim: &mut bool) {
    if params.is_empty() {
        *fg = None;
        *bold = false;
        *dim = false;
        return;
    }
    for part in params.split(';') {
        let code = part.parse::<u16>().unwrap_or(0);
        match code {
            0 => {
                *fg = None;
                *bold = false;
                *dim = false;
            }
            1 => *bold = true,
            2 => *dim = true,
            22 => {
                *bold = false;
                *dim = false;
            }
            39 => *fg = None,
            30 => *fg = Some(AnsiColor::Black),
            31 => *fg = Some(AnsiColor::Red),
            32 => *fg = Some(AnsiColor::Green),
            33 => *fg = Some(AnsiColor::Yellow),
            34 => *fg = Some(AnsiColor::Blue),
            35 => *fg = Some(AnsiColor::Magenta),
            36 => *fg = Some(AnsiColor::Cyan),
            37 => *fg = Some(AnsiColor::White),
            90 => *fg = Some(AnsiColor::BrightBlack),
            91 => *fg = Some(AnsiColor::BrightRed),
            92 => *fg = Some(AnsiColor::BrightGreen),
            93 => *fg = Some(AnsiColor::BrightYellow),
            94 => *fg = Some(AnsiColor::BrightBlue),
            95 => *fg = Some(AnsiColor::BrightMagenta),
            96 => *fg = Some(AnsiColor::BrightCyan),
            97 => *fg = Some(AnsiColor::BrightWhite),
            _ => {}
        }
    }
}
