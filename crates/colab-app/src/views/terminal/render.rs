// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! GPUI rendering for [`TerminalPanel`]: mode switcher toolbar, SSH keygen
//! banner, ANSI-colored PTY screen grid, and Structured Command Console.

use colab_core::{PtyTerminalSession, TerminalColor, parse_ansi_segments};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render,
    Rgba, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};

use super::{TerminalMode, TerminalPanel};

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_cmd_input(window, cx);
        let theme = cx.theme();
        let app = self.app_state.read(cx);

        let no_session_title = app.t("terminal.no_session_title").to_owned();
        let no_session_desc = app.t("terminal.no_session_desc").to_owned();
        let connect_lbl = app.t("terminal.connect_ssh").to_owned();
        let disconnect_lbl = app.t("terminal.disconnect").to_owned();
        let fallback_lbl = app.t("terminal.mode_console").to_owned();
        let pty_lbl = app.t("terminal.mode_ssh").to_owned();
        let keygen_lbl = app.t("terminal.generate_key").to_owned();
        let run_lbl = app.t("terminal.run_cmd").to_owned();
        let clear_lbl = app.t("activity.clear").to_owned();
        let pty_hint = app.t("terminal.pty_hint").to_owned();

        if self.bound_session_key.is_none() {
            return crate::views::style::runtime_prompt(
                &self.app_state,
                "square-terminal",
                no_session_title,
                no_session_desc,
                cx,
            );
        }

        let is_pty_connected = self.pty.as_ref().is_some_and(PtyTerminalSession::is_alive);
        let needs_key = self
            .ssh_info
            .as_ref()
            .is_some_and(|i| i.ssh_available && !i.has_ssh_key);

        let mut toolbar = h_flex()
            .flex_wrap()
            .w_full()
            .px_3()
            .py_2()
            .justify_between()
            .items_center()
            .gap_2()
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("term-mode-ssh")
                            .primary_if(self.mode == TerminalMode::PtySsh)
                            .label(pty_lbl)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = TerminalMode::PtySsh;
                                if this.pty.is_none() {
                                    this.connect_ssh(cx);
                                } else {
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("term-mode-console")
                            .primary_if(self.mode == TerminalMode::FallbackConsole)
                            .label(fallback_lbl)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = TerminalMode::FallbackConsole;
                                cx.notify();
                            })),
                    ),
            );

        let mut right_actions = h_flex().flex_wrap().items_center().gap_2();
        if self.mode == TerminalMode::PtySsh {
            right_actions = right_actions
                .child(
                    Button::new("term-connect")
                        .primary()
                        .icon(crate::views::style::icon("plug"))
                        .label(connect_lbl)
                        .disabled(self.connecting)
                        .on_click(cx.listener(|this, _, _, cx| this.connect_ssh(cx))),
                )
                .child(
                    Button::new("term-ctrl-c")
                        .label("Ctrl+C")
                        .disabled(!is_pty_connected)
                        .on_click(cx.listener(|this, _, _, cx| this.send_pty_bytes(b"\x03", cx))),
                )
                .child(
                    Button::new("term-nvsmi")
                        .label("nvidia-smi -l 1")
                        .disabled(!is_pty_connected)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.send_pty_bytes(b"nvidia-smi -l 1\r", cx);
                        })),
                )
                .child(
                    Button::new("term-disconnect")
                        .danger()
                        .icon(crate::views::style::icon("unplug"))
                        .label(disconnect_lbl)
                        .disabled(!is_pty_connected)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.disconnect_pty();
                            cx.notify();
                        })),
                );
        } else {
            right_actions = right_actions
                .child(
                    Button::new("term-quick-nvsmi")
                        .label("nvidia-smi")
                        .disabled(self.running_oneshot)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_oneshot_command("nvidia-smi".to_owned(), cx);
                        })),
                )
                .child(
                    Button::new("term-quick-ls")
                        .label("ls -la /content")
                        .disabled(self.running_oneshot)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_oneshot_command("ls -la /content".to_owned(), cx);
                        })),
                )
                .child(
                    Button::new("term-clear-console")
                        .icon(crate::views::style::icon("eraser"))
                        .label(clear_lbl)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.console_history.clear();
                            cx.notify();
                        })),
                );
        }
        toolbar = toolbar.child(right_actions);

        let mut root = v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                this.handle_key_down(ev, cx);
            }))
            .bg(theme.background)
            .child(toolbar);

        if let Some(reason) = &self.fallback_reason {
            let mut banner = h_flex()
                .w_full()
                .px_3()
                .py_2()
                .justify_between()
                .items_center()
                .gap_2()
                .bg(theme.secondary)
                .border_b_1()
                .border_color(theme.warning)
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.warning)
                        .child(reason.clone()),
                );
            if needs_key {
                banner = banner.child(
                    Button::new("term-keygen-btn")
                        .primary()
                        .label(keygen_lbl)
                        .disabled(self.generating_key)
                        .on_click(cx.listener(|this, _, _, cx| this.generate_ssh_key(cx))),
                );
            }
            root = root.child(banner);
        }

        if self.mode == TerminalMode::PtySsh {
            let mut screen = v_flex()
                .id("pty-screen")
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .p_3()
                .gap(px(1.0))
                .bg(Rgba {
                    r: 0.07,
                    g: 0.08,
                    b: 0.11,
                    a: 1.0,
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                }));

            if let Some(snap) = &self.pty_snapshot {
                for row in &snap.rows {
                    let mut line_el = h_flex().w_full().min_h(px(16.0));
                    if row.spans.is_empty() {
                        line_el = line_el.child(div().text_xs().child(" "));
                    } else {
                        for span in &row.spans {
                            let color = match span.fg {
                                TerminalColor::Default => Rgba {
                                    r: 0.88,
                                    g: 0.90,
                                    b: 0.94,
                                    a: 1.0,
                                },
                                TerminalColor::Rgb(r, g, b) => Rgba {
                                    r: f32::from(r) / 255.0,
                                    g: f32::from(g) / 255.0,
                                    b: f32::from(b) / 255.0,
                                    a: 1.0,
                                },
                            };
                            let mut seg =
                                div().text_xs().text_color(color).child(span.text.clone());
                            if span.bold {
                                seg = seg.font_weight(FontWeight::BOLD);
                            }
                            line_el = line_el.child(seg);
                        }
                    }
                    screen = screen.child(line_el);
                }
            } else {
                screen = screen.items_center().justify_center().child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(pty_hint),
                );
            }
            root = root.child(screen);
        } else {
            let mut log_area = v_flex()
                .id("console-history")
                .overflow_y_scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .p_3()
                .gap_2()
                .bg(Rgba {
                    r: 0.07,
                    g: 0.08,
                    b: 0.11,
                    a: 1.0,
                });

            for entry in &self.console_history {
                let mut block = v_flex()
                    .w_full()
                    .p_2()
                    .gap_1()
                    .rounded(px(6.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(if entry.exit_code == 0 {
                        theme.border
                    } else {
                        theme.danger
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.primary)
                                    .child(format!("$ {}", entry.command)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if entry.exit_code == 0 {
                                        theme.success
                                    } else {
                                        theme.danger
                                    })
                                    .child(format!(
                                        "exit {} · {} ms",
                                        entry.exit_code, entry.duration_ms
                                    )),
                            ),
                    );

                if !entry.stdout.is_empty() {
                    let mut out_lines = v_flex().w_full();
                    for raw_line in entry.stdout.lines().take(60) {
                        let segments = parse_ansi_segments(raw_line);
                        let mut line_row = h_flex().w_full();
                        for seg in segments {
                            line_row = line_row.child(
                                div().text_xs().text_color(theme.foreground).child(seg.text),
                            );
                        }
                        out_lines = out_lines.child(line_row);
                    }
                    block = block.child(out_lines);
                }

                if !entry.stderr.is_empty() {
                    block = block.child(
                        div()
                            .text_xs()
                            .text_color(theme.danger)
                            .child(entry.stderr.clone()),
                    );
                }
                log_area = log_area.child(block);
            }

            let mut cmd_bar = h_flex()
                .w_full()
                .p_2()
                .gap_2()
                .bg(theme.secondary)
                .border_t_1()
                .border_color(theme.border)
                .items_center();

            if let Some(input) = &self.cmd_input {
                let input_run = input.clone();
                cmd_bar = cmd_bar
                    .child(div().flex_1().child(Input::new(input)))
                    .child(
                        Button::new("term-run-oneshot")
                            .primary()
                            .icon(crate::views::style::icon("play"))
                            .label(run_lbl)
                            .disabled(self.running_oneshot)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let cmd = input_run.read(cx).value().to_string();
                                this.run_oneshot_command(cmd, cx);
                            })),
                    );
            }

            root = root.child(log_area).child(cmd_bar);
        }

        root
    }
}

trait PrimaryIfExt: Sized {
    fn primary_if(self, cond: bool) -> Self;
}

impl PrimaryIfExt for Button {
    fn primary_if(self, cond: bool) -> Self {
        if cond { self.primary() } else { self }
    }
}
