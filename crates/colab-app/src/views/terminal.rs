// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Bottom/center dock panel providing an interactive PTY/SSH terminal powered
//! by `portable-pty` + `alacritty_terminal`, an optional user-consented
//! `~/.ssh/id_ed25519` key generator, and an automatic Structured Command
//! Console fallback (`shell.exec_oneshot`) whenever SSH is unavailable or
//! rate-limited (HTTP 429).

use std::sync::Arc;
use std::time::{Duration, Instant};

use colab_core::{
    DEFAULT_TERMINAL_COLS, DEFAULT_TERMINAL_ROWS, PtyTerminalSession, TerminalSnapshot,
};
use colab_protocol::{
    SessionRuntimeStatus, ShellExecOneshotParams, SshConnectionInfoParams, SshConnectionInfoResult,
    SshGenerateKeyParams,
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, Subscription, Window,
};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::input::{InputEvent, InputState};

use crate::app_state::{AppState, NoticeLevel};
use crate::bridge::{call_shell_exec_oneshot, call_ssh_connection_info, call_ssh_generate_key};

mod render;

/// Stable panel registry identifier for [`TerminalPanel`].
pub const TERMINAL_PANEL_NAME: &str = "TerminalPanel";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TerminalMode {
    PtySsh,
    FallbackConsole,
}

#[derive(Debug, Clone)]
struct ConsoleEntry {
    command: String,
    stdout: String,
    stderr: String,
    exit_code: i32,
    duration_ms: u64,
}

/// Dockable interactive PTY/SSH terminal with automatic structured console fallback.
pub struct TerminalPanel {
    app_state: Entity<AppState>,
    focus_handle: FocusHandle,
    mode: TerminalMode,
    bound_session_key: Option<(String, String)>,
    ssh_info: Option<SshConnectionInfoResult>,
    pty: Option<PtyTerminalSession>,
    pty_started_at: Option<Instant>,
    pty_snapshot: Option<TerminalSnapshot>,
    connecting: bool,
    generating_key: bool,
    running_oneshot: bool,
    fallback_reason: Option<String>,
    console_history: Vec<ConsoleEntry>,
    cmd_input: Option<Entity<InputState>>,
    _cmd_sub: Option<Subscription>,
    _app_sub: Subscription,
}

impl TerminalPanel {
    /// Creates a new [`TerminalPanel`] observing [`AppState`] and polling any
    /// active PTY session at ~25 FPS for responsive `htop` / `nvidia-smi -l 1`.
    pub fn new(app_state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let app_sub = cx.observe(&app_state, |this, _, cx| {
            this.sync_session_binding(cx);
            cx.notify();
        });
        let panel = Self {
            app_state,
            focus_handle: cx.focus_handle(),
            mode: TerminalMode::PtySsh,
            bound_session_key: None,
            ssh_info: None,
            pty: None,
            pty_started_at: None,
            pty_snapshot: None,
            connecting: false,
            generating_key: false,
            running_oneshot: false,
            fallback_reason: None,
            console_history: Vec::new(),
            cmd_input: None,
            _cmd_sub: None,
            _app_sub: app_sub,
        };
        panel.start_pty_refresh_loop(cx);
        panel
    }

    fn active_target(&self, cx: &App) -> Option<(String, String)> {
        let app = self.app_state.read(cx);
        let sess = app.selected_session()?;
        let target = if sess.status == SessionRuntimeStatus::Orphaned {
            sess.endpoint.clone()
        } else {
            sess.name.clone()
        };
        Some((sess.account_id.clone(), target))
    }

    fn sync_session_binding(&mut self, cx: &mut Context<Self>) {
        let next = self.active_target(cx);
        if next != self.bound_session_key {
            self.disconnect_pty();
            self.bound_session_key = next;
            self.ssh_info = None;
            self.fallback_reason = None;
            self.console_history.clear();
            cx.notify();
        }
    }

    fn disconnect_pty(&mut self) {
        if let Some(mut session) = self.pty.take() {
            session.kill();
        }
        self.pty_started_at = None;
        self.pty_snapshot = None;
    }

    fn start_pty_refresh_loop(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(45))
                    .await;
                let res = this.update(cx, |panel, cx| {
                    if let Some(pty) = &panel.pty {
                        let snap = pty.snapshot();
                        let died_early = !snap.alive
                            && panel
                                .pty_started_at
                                .is_some_and(|t| t.elapsed() < Duration::from_secs(6));
                        if died_early {
                            let output_text: String = snap
                                .rows
                                .iter()
                                .map(|r| {
                                    r.spans
                                        .iter()
                                        .map(|s| s.text.as_str())
                                        .collect::<String>()
                                })
                                .collect::<Vec<_>>()
                                .join("\n");
                            let reason = if output_text.contains("429") {
                                "SSH connection hit Colab HTTP 429 rate limit. Switched to Structured Command Console."
                                    .to_owned()
                            } else {
                                format!(
                                    "SSH PTY closed early ({}). Switched to Structured Command Console.",
                                    snap.exit_status
                                        .clone()
                                        .unwrap_or_else(|| "connection closed".to_owned())
                                )
                            };
                            panel.disconnect_pty();
                            panel.mode = TerminalMode::FallbackConsole;
                            panel.fallback_reason = Some(reason);
                            cx.notify();
                            return;
                        }
                        if panel.pty_snapshot.as_ref() != Some(&snap) {
                            panel.pty_snapshot = Some(snap);
                            cx.notify();
                        }
                    }
                });
                if res.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn connect_ssh(&mut self, cx: &mut Context<Self>) {
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        self.disconnect_pty();
        self.connecting = true;
        self.fallback_reason = None;
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let info_res = cx
                .background_executor()
                .spawn(async move {
                    call_ssh_connection_info(
                        &shared,
                        SshConnectionInfoParams {
                            account_id,
                            session,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.connecting = false;
                match info_res {
                    Ok(info) => {
                        let can_launch = info.can_launch_pty;
                        let prog = info.program.clone();
                        let args = info.args.clone();
                        let reason = info.fallback_reason.clone();
                        panel.ssh_info = Some(info);

                        if can_launch && let Some(program) = prog {
                            match PtyTerminalSession::spawn(
                                &program,
                                &args,
                                DEFAULT_TERMINAL_COLS,
                                DEFAULT_TERMINAL_ROWS,
                            ) {
                                Ok(pty) => {
                                    panel.pty_snapshot = Some(pty.snapshot());
                                    panel.pty_started_at = Some(Instant::now());
                                    panel.pty = Some(pty);
                                    panel.mode = TerminalMode::PtySsh;
                                    panel.fallback_reason = None;
                                }
                                Err(err) => {
                                    panel.mode = TerminalMode::FallbackConsole;
                                    panel.fallback_reason = Some(format!(
                                        "Failed to launch local PTY ({err}). Using Structured Command Console."
                                    ));
                                }
                            }
                        } else {
                            panel.mode = TerminalMode::FallbackConsole;
                            panel.fallback_reason = reason.or_else(|| {
                                Some("SSH unavailable. Using Structured Command Console.".to_owned())
                            });
                        }
                    }
                    Err(err) => {
                        panel.mode = TerminalMode::FallbackConsole;
                        panel.fallback_reason = Some(format!(
                            "SSH lookup failed: {}. Using Structured Command Console.",
                            err.message
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn generate_ssh_key(&mut self, cx: &mut Context<Self>) {
        if self.generating_key {
            return;
        }
        self.generating_key = true;
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_ssh_generate_key(&shared, SshGenerateKeyParams { overwrite: false })
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.generating_key = false;
                match res {
                    Ok(gen_res) => {
                        panel.app_state.update(cx, |app, cx| {
                            app.push_activity(NoticeLevel::Success, gen_res.message.clone());
                            cx.notify();
                        });
                        panel.connect_ssh(cx);
                    }
                    Err(err) => {
                        panel.fallback_reason = Some(err.message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn send_pty_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if let Some(pty) = self.pty.as_mut()
            && let Err(err) = pty.write_bytes(bytes)
        {
            self.fallback_reason = Some(err);
            self.mode = TerminalMode::FallbackConsole;
            self.disconnect_pty();
            cx.notify();
        }
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.mode != TerminalMode::PtySsh || self.pty.is_none() {
            return;
        }
        let ks = &event.keystroke;
        if ks.modifiers.control {
            if ks.key.eq_ignore_ascii_case("c") {
                self.send_pty_bytes(b"\x03", cx);
                return;
            }
            if ks.key.eq_ignore_ascii_case("d") {
                self.send_pty_bytes(b"\x04", cx);
                return;
            }
            if ks.key.eq_ignore_ascii_case("l") {
                self.send_pty_bytes(b"\x0c", cx);
                return;
            }
            if ks.key.eq_ignore_ascii_case("z") {
                self.send_pty_bytes(b"\x1a", cx);
                return;
            }
        }
        match ks.key.as_str() {
            "enter" => self.send_pty_bytes(b"\r", cx),
            "backspace" => self.send_pty_bytes(b"\x7f", cx),
            "tab" => self.send_pty_bytes(b"\t", cx),
            "escape" => self.send_pty_bytes(b"\x1b", cx),
            "up" => self.send_pty_bytes(b"\x1b[A", cx),
            "down" => self.send_pty_bytes(b"\x1b[B", cx),
            "right" => self.send_pty_bytes(b"\x1b[C", cx),
            "left" => self.send_pty_bytes(b"\x1b[D", cx),
            "space" => self.send_pty_bytes(b" ", cx),
            _ => {
                if let Some(ch) = &ks.key_char {
                    self.send_pty_bytes(ch.as_bytes(), cx);
                }
            }
        }
    }

    fn run_oneshot_command(&mut self, command: String, cx: &mut Context<Self>) {
        let trimmed = command.trim().to_owned();
        if trimmed.is_empty() || self.running_oneshot {
            return;
        }
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        self.running_oneshot = true;
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        let cmd_for_rpc = trimmed.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_shell_exec_oneshot(
                        &shared,
                        ShellExecOneshotParams {
                            account_id,
                            session,
                            command: cmd_for_rpc,
                            timeout_secs: Some(60.0),
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.running_oneshot = false;
                match res {
                    Ok(out) => {
                        panel.console_history.push(ConsoleEntry {
                            command: trimmed,
                            stdout: out.stdout,
                            stderr: out.stderr,
                            exit_code: out.exit_code,
                            duration_ms: out.duration_ms,
                        });
                        if panel.console_history.len() > 80 {
                            panel.console_history.remove(0);
                        }
                    }
                    Err(err) => {
                        panel.console_history.push(ConsoleEntry {
                            command: trimmed,
                            stdout: String::new(),
                            stderr: err.message,
                            exit_code: 1,
                            duration_ms: 0,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_cmd_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cmd_input.is_some() {
            return;
        }
        let placeholder = self
            .app_state
            .read(cx)
            .t("terminal.cmd_placeholder")
            .to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let sub = cx.subscribe(&input, |this, state, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let cmd = state.read(cx).value().to_string();
                this.run_oneshot_command(cmd, cx);
            }
        });
        self.cmd_input = Some(input);
        self._cmd_sub = Some(sub);
    }
}

impl Drop for TerminalPanel {
    fn drop(&mut self) {
        self.disconnect_pty();
    }
}

impl EventEmitter<PanelEvent> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for TerminalPanel {
    fn panel_name(&self) -> &'static str {
        TERMINAL_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for TerminalPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.app_state.read(cx).t("panel.terminal").to_owned()
    }
}
