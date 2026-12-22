// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Local PTY (`portable-pty`) and ANSI/VT100 terminal emulator
//! (`alacritty_terminal`) engine powering the interactive SSH terminal panel.
//!
//! Feeds raw PTY output bytes through `alacritty_terminal::vte::ansi::Processor`
//! into a virtual terminal grid supporting full ANSI colors, cursor positioning,
//! `Tab` completion, `Ctrl+C`, `htop`, and `nvidia-smi -l 1`. Terminates child
//! processes deterministically on [`PtyTerminalSession::kill`] or [`Drop`].

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

/// Default terminal width in character columns.
pub const DEFAULT_TERMINAL_COLS: u16 = 100;

/// Default terminal height in character rows.
pub const DEFAULT_TERMINAL_ROWS: u16 = 28;

/// Resolved foreground color classification for a terminal span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalColor {
    /// Default theme foreground color.
    Default,
    /// Explicit 24-bit RGB color (from named ANSI palette, 256-color cube, or truecolor).
    Rgb(u8, u8, u8),
}

/// Coalesced run of adjacent cells on a single row sharing identical styling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpan {
    /// Contiguous UTF-8 text of the span.
    pub text: String,
    /// Foreground color of the span.
    pub fg: TerminalColor,
    /// Whether the span is rendered in bold weight.
    pub bold: bool,
}

/// Single visible row inside a [`TerminalSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalRow {
    /// Styled spans composing this row from left to right.
    pub spans: Vec<TerminalSpan>,
}

/// Immutable snapshot of the visible terminal grid suitable for UI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSnapshot {
    /// Visible screen rows from top to bottom.
    pub rows: Vec<TerminalRow>,
    /// Zero-based cursor row within `rows`.
    pub cursor_row: usize,
    /// Zero-based cursor column within the active row.
    pub cursor_col: usize,
    /// `true` while the underlying PTY child process is still running.
    pub alive: bool,
    /// Optional exit summary once the PTY child terminates.
    pub exit_status: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct TermDimensions {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermDimensions {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Event listener forwarding VT100/ConPTY query replies (such as DSR `\x1b[6n`
/// cursor position reports) back to the PTY writer when attached.
struct PtyEventListener {
    writer: Option<Arc<Mutex<Box<dyn Write + Send>>>>,
}

impl PtyEventListener {
    fn detached() -> Self {
        Self { writer: None }
    }

    fn attached(writer: Arc<Mutex<Box<dyn Write + Send>>>) -> Self {
        Self {
            writer: Some(writer),
        }
    }
}

impl EventListener for PtyEventListener {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(response) = event
            && let Some(writer) = &self.writer
            && let Ok(mut guard) = writer.lock()
        {
            let _ = guard.write_all(response.as_bytes());
            let _ = guard.flush();
        }
    }
}

/// Pure in-memory ANSI/VT100 terminal screen buffer backed by `alacritty_terminal`.
pub struct TerminalEmulator {
    term: Term<PtyEventListener>,
    processor: Processor,
    cols: usize,
    rows: usize,
}

impl TerminalEmulator {
    /// Creates a new standalone VT100/ANSI terminal grid with the given dimensions.
    pub fn new(cols: u16, rows: u16) -> Self {
        Self::with_listener(cols, rows, PtyEventListener::detached())
    }

    fn with_listener(cols: u16, rows: u16, listener: PtyEventListener) -> Self {
        let cols_usize = usize::from(cols.max(20));
        let rows_usize = usize::from(rows.max(5));
        let dims = TermDimensions {
            cols: cols_usize,
            rows: rows_usize,
        };
        let term = Term::new(Config::default(), &dims, listener);
        Self {
            term,
            processor: Processor::new(),
            cols: cols_usize,
            rows: rows_usize,
        }
    }

    /// Feeds raw PTY output bytes into the VT100/ANSI state machine.
    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        self.processor.advance(&mut self.term, bytes);
    }

    /// Resizes the virtual terminal grid while preserving scrollback.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols_usize = usize::from(cols.max(20));
        let rows_usize = usize::from(rows.max(5));
        if cols_usize == self.cols && rows_usize == self.rows {
            return;
        }
        self.cols = cols_usize;
        self.rows = rows_usize;
        let dims = TermDimensions {
            cols: cols_usize,
            rows: rows_usize,
        };
        self.term.resize(dims);
    }

    /// Captures a coalesced, immutable snapshot of the current visible screen.
    pub fn snapshot(&self, alive: bool, exit_status: Option<String>) -> TerminalSnapshot {
        let grid = self.term.grid();
        let mut out_rows = Vec::with_capacity(self.rows);

        for row_idx in 0..self.rows {
            let line = Line(row_idx as i32);
            let mut spans: Vec<TerminalSpan> = Vec::new();
            let mut current_fg = TerminalColor::Default;
            let mut current_bold = false;
            let mut current_text = String::new();

            for col_idx in 0..self.cols {
                let cell = &grid[line][Column(col_idx)];
                let fg = map_ansi_color(cell.fg);
                let bold = cell.flags.contains(Flags::BOLD);
                let ch = cell.c;

                if !current_text.is_empty() && (fg != current_fg || bold != current_bold) {
                    spans.push(TerminalSpan {
                        text: std::mem::take(&mut current_text),
                        fg: current_fg,
                        bold: current_bold,
                    });
                }
                current_fg = fg;
                current_bold = bold;
                current_text.push(ch);
            }

            if !current_text.is_empty() {
                let trimmed = current_text.trim_end_matches(' ');
                if !trimmed.is_empty() {
                    spans.push(TerminalSpan {
                        text: trimmed.to_owned(),
                        fg: current_fg,
                        bold: current_bold,
                    });
                }
            }

            out_rows.push(TerminalRow { spans });
        }

        let cursor = self.term.grid().cursor.point;
        let cursor_row = usize::try_from(cursor.line.0)
            .unwrap_or(0)
            .min(self.rows.saturating_sub(1));
        let cursor_col = cursor.column.0.min(self.cols.saturating_sub(1));

        TerminalSnapshot {
            rows: out_rows,
            cursor_row,
            cursor_col,
            alive,
            exit_status,
        }
    }

    /// Extracts plain visible screen text (useful for diagnostics and tests).
    pub fn plain_text(&self) -> String {
        let snap = self.snapshot(true, None);
        let mut lines: Vec<String> = snap
            .rows
            .into_iter()
            .map(|r| r.spans.into_iter().map(|s| s.text).collect::<String>())
            .collect();
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }
}

/// Active local PTY child process wired to a background [`TerminalEmulator`].
pub struct PtyTerminalSession {
    master: Box<dyn MasterPty + Send>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    emulator: Arc<Mutex<TerminalEmulator>>,
    alive: Arc<AtomicBool>,
    exit_status: Arc<Mutex<Option<String>>>,
    _reader_thread: Option<JoinHandle<()>>,
}

impl PtyTerminalSession {
    /// Spawns `program` with `args` inside a native ConPTY/POSIX PTY.
    pub fn spawn(program: &str, args: &[String], cols: u16, rows: u16) -> Result<Self, String> {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows: rows.max(5),
            cols: cols.max(20),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system
            .openpty(size)
            .map_err(|err| format!("failed to open local PTY: {err}"))?;

        let mut cmd = CommandBuilder::new(program);
        for arg in args {
            cmd.arg(arg);
        }
        cmd.env("TERM", "xterm-256color");

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|err| format!("failed to spawn PTY command '{program}': {err}"))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|err| format!("failed to clone PTY reader: {err}"))?;
        let raw_writer = pair
            .master
            .take_writer()
            .map_err(|err| format!("failed to acquire PTY writer: {err}"))?;
        let writer = Arc::new(Mutex::new(raw_writer));

        let emulator = Arc::new(Mutex::new(TerminalEmulator::with_listener(
            cols,
            rows,
            PtyEventListener::attached(Arc::clone(&writer)),
        )));
        let alive = Arc::new(AtomicBool::new(true));
        let exit_status = Arc::new(Mutex::new(None));
        let child_arc: Arc<Mutex<Box<dyn Child + Send + Sync>>> = Arc::new(Mutex::new(child));

        let emu_bg = Arc::clone(&emulator);
        let alive_bg = Arc::clone(&alive);
        let exit_bg = Arc::clone(&exit_status);
        let child_bg = Arc::clone(&child_arc);

        let reader_thread = thread::Builder::new()
            .name("colab-pty-reader".to_owned())
            .spawn(move || {
                let mut buf = [0_u8; 4096];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if let Ok(mut emu) = emu_bg.lock() {
                                emu.feed_bytes(&buf[..n]);
                            }
                        }
                        Err(_) => break,
                    }
                }
                let summary = child_bg
                    .lock()
                    .ok()
                    .and_then(|mut c| c.wait().ok())
                    .map(|status| format!("Process exited ({status})"))
                    .or_else(|| Some("PTY session closed".to_owned()));
                if let Ok(mut guard) = exit_bg.lock() {
                    *guard = summary;
                }
                alive_bg.store(false, Ordering::SeqCst);
            })
            .map_err(|err| format!("failed to spawn PTY reader thread: {err}"))?;

        Ok(Self {
            master: pair.master,
            writer,
            child: child_arc,
            emulator,
            alive,
            exit_status,
            _reader_thread: Some(reader_thread),
        })
    }

    /// Writes raw input bytes (keystrokes, `Tab`, `Ctrl+C`, etc.) to the PTY.
    pub fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), String> {
        let mut guard = self
            .writer
            .lock()
            .map_err(|_| "PTY writer lock poisoned".to_owned())?;
        guard
            .write_all(bytes)
            .map_err(|err| format!("PTY write failed: {err}"))?;
        guard
            .flush()
            .map_err(|err| format!("PTY flush failed: {err}"))
    }

    /// Resizes both the OS PTY and the internal VT100 emulator grid.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), String> {
        let size = PtySize {
            rows: rows.max(5),
            cols: cols.max(20),
            pixel_width: 0,
            pixel_height: 0,
        };
        self.master
            .resize(size)
            .map_err(|err| format!("PTY resize failed: {err}"))?;
        if let Ok(mut emu) = self.emulator.lock() {
            emu.resize(cols, rows);
        }
        Ok(())
    }

    /// Returns `true` while the PTY child process is still active.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Captures a thread-safe snapshot of the current terminal grid.
    pub fn snapshot(&self) -> TerminalSnapshot {
        let is_alive = self.is_alive();
        let exit = self.exit_status.lock().ok().and_then(|g| g.clone());
        if let Ok(emu) = self.emulator.lock() {
            emu.snapshot(is_alive, exit)
        } else {
            TerminalSnapshot {
                rows: Vec::new(),
                cursor_row: 0,
                cursor_col: 0,
                alive: is_alive,
                exit_status: exit,
            }
        }
    }

    /// Terminates the underlying PTY child process deterministically.
    pub fn kill(&mut self) {
        if let Ok(mut guard) = self.child.lock() {
            let _ = guard.kill();
        }
        self.alive.store(false, Ordering::SeqCst);
    }
}

impl Drop for PtyTerminalSession {
    fn drop(&mut self) {
        self.kill();
    }
}

fn map_ansi_color(color: Color) -> TerminalColor {
    match color {
        Color::Spec(rgb) => TerminalColor::Rgb(rgb.r, rgb.g, rgb.b),
        Color::Named(named) => match named {
            NamedColor::Black => TerminalColor::Rgb(30, 34, 42),
            NamedColor::Red | NamedColor::BrightRed => TerminalColor::Rgb(243, 139, 168),
            NamedColor::Green | NamedColor::BrightGreen => TerminalColor::Rgb(166, 227, 161),
            NamedColor::Yellow | NamedColor::BrightYellow => TerminalColor::Rgb(249, 226, 175),
            NamedColor::Blue | NamedColor::BrightBlue => TerminalColor::Rgb(137, 180, 250),
            NamedColor::Magenta | NamedColor::BrightMagenta => TerminalColor::Rgb(203, 166, 247),
            NamedColor::Cyan | NamedColor::BrightCyan => TerminalColor::Rgb(148, 226, 213),
            NamedColor::White | NamedColor::BrightWhite => TerminalColor::Rgb(235, 240, 250),
            NamedColor::BrightBlack => TerminalColor::Rgb(127, 132, 156),
            _ => TerminalColor::Default,
        },
        Color::Indexed(idx) => map_indexed_256(idx),
    }
}

fn map_indexed_256(idx: u8) -> TerminalColor {
    match idx {
        0 => TerminalColor::Rgb(30, 34, 42),
        1 | 9 => TerminalColor::Rgb(243, 139, 168),
        2 | 10 => TerminalColor::Rgb(166, 227, 161),
        3 | 11 => TerminalColor::Rgb(249, 226, 175),
        4 | 12 => TerminalColor::Rgb(137, 180, 250),
        5 | 13 => TerminalColor::Rgb(203, 166, 247),
        6 | 14 => TerminalColor::Rgb(148, 226, 213),
        7 | 15 => TerminalColor::Rgb(235, 240, 250),
        8 => TerminalColor::Rgb(127, 132, 156),
        16..=231 => {
            let n = idx - 16;
            let r = (n / 36) * 51;
            let g = ((n % 36) / 6) * 51;
            let b = (n % 6) * 51;
            TerminalColor::Rgb(r, g, b)
        }
        232..=255 => {
            let v = 8_u8.saturating_add((idx - 232).saturating_mul(10));
            TerminalColor::Rgb(v, v, v)
        }
    }
}
