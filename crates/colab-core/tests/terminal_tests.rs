// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Unit and integration tests for the `colab-core` VT100/ANSI terminal
//! emulator and local `portable-pty` process lifecycle.

use std::time::{Duration, Instant};

use colab_core::{PtyTerminalSession, TerminalColor, TerminalEmulator};

#[test]
fn terminal_emulator_parses_ansi_colors_cursor_moves_and_resize() {
    let mut emu = TerminalEmulator::new(80, 12);
    emu.feed_bytes(b"\x1b[1;32mGPU Ready\x1b[0m\r\n");
    emu.feed_bytes(b"progress: 10%\rprogress: 100%\r\n");

    let text = emu.plain_text();
    assert!(text.contains("GPU Ready"));
    assert!(text.contains("progress: 100%"));
    assert!(!text.contains("10%"));

    let snap = emu.snapshot(true, None);
    let first_row = &snap.rows[0];
    assert!(!first_row.spans.is_empty());
    assert!(first_row.spans[0].bold);
    assert_eq!(first_row.spans[0].fg, TerminalColor::Rgb(166, 227, 161));

    // Resizing should clamp tiny sizes safely without panicking.
    emu.resize(10, 2);
    let resized_snap = emu.snapshot(true, None);
    assert_eq!(resized_snap.rows.len(), 5);
}

#[test]
fn pty_session_spawns_captures_output_and_cleans_up() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", Vec::<String>::new());
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", Vec::<String>::new());

    let mut session = PtyTerminalSession::spawn(program, &args, 80, 16)?;
    session.write_bytes(b"echo COLAB_PTY_OK\r\n")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_output = false;
    let mut last_screen = String::new();
    while Instant::now() < deadline {
        let snap = session.snapshot();
        let joined: String = snap
            .rows
            .iter()
            .map(|r| r.spans.iter().map(|s| s.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        if joined.contains("COLAB_PTY_OK") {
            saw_output = true;
            break;
        }
        last_screen = joined;
        std::thread::sleep(Duration::from_millis(50));
    }

    session.kill();
    let final_snap = session.snapshot();
    assert!(
        saw_output,
        "PTY output did not contain expected marker. alive={}, exit={:?}, Captured:\n{last_screen}",
        final_snap.alive, final_snap.exit_status
    );
    Ok(())
}
