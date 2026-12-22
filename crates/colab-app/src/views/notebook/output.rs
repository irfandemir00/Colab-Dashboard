// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Rich notebook cell output rendering: ANSI-colored streams, `tqdm` progress
//! output, collapsible long logs, Markdown/HTML outputs, inline PNG/JPEG plots
//! with zoom & disk export, and colored Python tracebacks.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use colab_core::{AnsiColor, CellOutput, StreamKind, decode_base64, parse_ansi_segments};
use gpui::{
    AnyElement, App, Entity, FontWeight, Hsla, Image, ImageFormat, IntoElement, ObjectFit,
    ParentElement, Styled, StyledImage, Window, div, img, px, rgb,
};
use gpui_component::button::Button;
use gpui_component::text::TextView;
use gpui_component::{ActiveTheme, Theme, WindowExt, h_flex, v_flex};
use serde_json::Value;

use crate::app_state::{AppState, NoticeLevel};
use crate::notebook_state::NotebookState;

/// Threshold of output lines above which a fold/expand toggle is offered.
const FOLD_LINE_THRESHOLD: usize = 28;

/// Renders all outputs belonging to a single notebook cell.
pub fn render_cell_outputs(
    cell_index: usize,
    outputs: &[CellOutput],
    collapsed: bool,
    app_state: &Entity<AppState>,
    notebook_state: &Entity<NotebookState>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let app = app_state.read(cx);
    let expand_label = app.t("notebook.expand_output").to_owned();
    let collapse_label = app.t("notebook.collapse_output").to_owned();

    let total_lines: usize = outputs
        .iter()
        .map(|o| match o {
            CellOutput::Stream { text, .. } => text.lines().count(),
            CellOutput::Error { traceback, .. } => traceback.len() + 1,
            _ => 2,
        })
        .sum();

    let mut container = v_flex()
        .w_full()
        .gap_2()
        .p_3()
        .rounded(px(8.0))
        .bg(theme.background)
        .border_1()
        .border_color(theme.border);

    if total_lines > FOLD_LINE_THRESHOLD {
        let nb_toggle = notebook_state.clone();
        let btn_text = if collapsed {
            format!("{expand_label} ({total_lines})")
        } else {
            collapse_label
        };
        container = container.child(
            h_flex().w_full().justify_end().child(
                Button::new(("toggle-out-fold", cell_index))
                    .label(btn_text)
                    .on_click(move |_, _, cx| {
                        nb_toggle.update(cx, |nb, cx| nb.toggle_output_collapsed(cell_index, cx));
                    }),
            ),
        );
    }

    if collapsed {
        return container
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("... ({total_lines} lines collapsed)")),
            )
            .into_any_element();
    }

    for (out_ix, output) in outputs.iter().enumerate() {
        let uid = cell_index * 10_000 + out_ix;
        let rendered = match output {
            CellOutput::Stream { name, text } => render_stream(*name, text, theme),
            CellOutput::DisplayData { data, .. } => {
                render_mime_bundle(uid, data, app_state, theme, cx)
            }
            CellOutput::ExecuteResult {
                execution_count,
                data,
                ..
            } => {
                let mut block = v_flex().w_full().gap_1();
                if let Some(count) = execution_count {
                    block = block.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("Out[{count}]:")),
                    );
                }
                block
                    .child(render_mime_bundle(uid, data, app_state, theme, cx))
                    .into_any_element()
            }
            CellOutput::Error {
                ename,
                evalue,
                traceback,
            } => render_error_output(ename, evalue, traceback, theme),
        };
        container = container.child(rendered);
    }

    container.into_any_element()
}

fn render_stream(stream: StreamKind, text: &str, theme: &Theme) -> AnyElement {
    let default_fg = match stream {
        StreamKind::Stdout => theme.foreground,
        StreamKind::Stderr => theme.warning,
    };
    let mut block = v_flex().w_full().gap(px(1.0));
    if stream == StreamKind::Stderr {
        block = block.px_2().py_1().rounded(px(4.0)).bg(theme.secondary);
    }
    for line in text.split('\n') {
        block = block.child(render_ansi_line(line, default_fg, theme));
    }
    block.into_any_element()
}

fn render_mime_bundle(
    uid: usize,
    data: &BTreeMap<String, Value>,
    app_state: &Entity<AppState>,
    theme: &Theme,
    cx: &App,
) -> AnyElement {
    if let Some(b64) = data.get("image/png").and_then(Value::as_str) {
        return render_inline_image(uid, ImageFormat::Png, "png", b64, app_state, theme, cx);
    }
    if let Some(b64) = data.get("image/jpeg").and_then(Value::as_str) {
        return render_inline_image(uid, ImageFormat::Jpeg, "jpg", b64, app_state, theme, cx);
    }
    if let Some(md) = data.get("text/markdown").and_then(Value::as_str) {
        return TextView::markdown(("out-md", uid), md.to_owned())
            .selectable(true)
            .into_any_element();
    }
    if let Some(html) = data.get("text/html").and_then(Value::as_str) {
        return TextView::html(("out-html", uid), html.to_owned())
            .selectable(true)
            .into_any_element();
    }
    if let Some(plain) = data.get("text/plain").and_then(Value::as_str) {
        let mut block = v_flex().w_full().gap(px(1.0));
        for line in plain.split('\n') {
            block = block.child(render_ansi_line(line, theme.foreground, theme));
        }
        return block.into_any_element();
    }

    div()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(format!(
            "[rich output: {}]",
            data.keys().cloned().collect::<Vec<_>>().join(", ")
        ))
        .into_any_element()
}

fn render_inline_image(
    uid: usize,
    format: ImageFormat,
    extension: &'static str,
    base64_str: &str,
    app_state: &Entity<AppState>,
    theme: &Theme,
    cx: &App,
) -> AnyElement {
    let bytes = match decode_base64(base64_str) {
        Ok(b) if !b.is_empty() => b,
        Ok(_) => {
            return div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("[empty image payload]")
                .into_any_element();
        }
        Err(err) => {
            return div()
                .text_xs()
                .text_color(theme.danger)
                .child(format!("Image decode error: {err}"))
                .into_any_element();
        }
    };

    let bytes_for_save = Arc::new(bytes.clone());
    let gpui_image = Arc::new(Image::from_bytes(format, bytes));
    let image_for_zoom = Arc::clone(&gpui_image);

    let zoom_label = app_state.read(cx).t("notebook.zoom_image").to_owned();
    let save_label = app_state.read(cx).t("notebook.save_image").to_owned();
    let state_for_save = app_state.clone();

    v_flex()
        .w_full()
        .gap_2()
        .child(
            div()
                .max_w(px(720.0))
                .max_h(px(480.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .bg(rgb(0xffffff))
                .p_1()
                .child(
                    img(gpui_image)
                        .w_full()
                        .max_h(px(460.0))
                        .object_fit(ObjectFit::Contain),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .child(Button::new(("zoom-img", uid)).label(zoom_label).on_click(
                    move |_, window, cx| {
                        open_image_zoom_dialog(Arc::clone(&image_for_zoom), window, cx);
                    },
                ))
                .child(Button::new(("save-img", uid)).label(save_label).on_click(
                    move |_, _, cx| {
                        save_image_bytes(
                            Arc::clone(&bytes_for_save),
                            extension,
                            state_for_save.clone(),
                            cx,
                        );
                    },
                )),
        )
        .into_any_element()
}

fn open_image_zoom_dialog(image: Arc<Image>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _window, _cx| {
        let preview = Arc::clone(&image);
        dialog
            .w(px(960.0))
            .overlay(true)
            .overlay_closable(true)
            .close_button(true)
            .child(
                div()
                    .w_full()
                    .max_h(px(720.0))
                    .rounded(px(8.0))
                    .bg(rgb(0xffffff))
                    .p_2()
                    .child(
                        img(preview)
                            .w_full()
                            .max_h(px(690.0))
                            .object_fit(ObjectFit::Contain),
                    ),
            )
    });
}

fn save_image_bytes(
    bytes: Arc<Vec<u8>>,
    extension: &'static str,
    app_state: Entity<AppState>,
    cx: &mut App,
) {
    let default_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let suggested = format!("plot.{extension}");
    let receiver = cx.prompt_for_new_path(&default_dir, Some(&suggested));
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(path))) = receiver.await {
            let outcome = fs::write(&path, bytes.as_slice());
            app_state.update(cx, |s, cx| match outcome {
                Ok(()) => {
                    s.push_activity(
                        NoticeLevel::Success,
                        format!("Saved plot image to '{}'", path.display()),
                    );
                    cx.notify();
                }
                Err(err) => {
                    s.push_activity(
                        NoticeLevel::Error,
                        format!("Failed to save plot image: {err}"),
                    );
                    cx.notify();
                }
            });
        }
    })
    .detach();
}

fn render_error_output(
    ename: &str,
    evalue: &str,
    traceback: &[String],
    theme: &Theme,
) -> AnyElement {
    let mut card = v_flex()
        .w_full()
        .gap_1()
        .p_3()
        .rounded(px(6.0))
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.danger)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.danger)
                .child(format!("{ename}: {evalue}")),
        );

    for line in traceback {
        for subline in line.split('\n') {
            card = card.child(render_ansi_line(subline, theme.foreground, theme));
        }
    }

    card.into_any_element()
}

fn render_ansi_line(line: &str, default_fg: Hsla, theme: &Theme) -> AnyElement {
    let segments = parse_ansi_segments(line);
    if segments.is_empty() {
        return div().h(px(14.0)).into_any_element();
    }

    let mut row = h_flex().w_full().flex_wrap().items_baseline();
    for seg in segments {
        let color = seg
            .fg
            .map(|ansi| ansi_to_hsla(ansi, theme))
            .unwrap_or(default_fg);
        let mut span = div()
            .text_xs()
            .font_family(theme.mono_font_family.clone())
            .text_color(color);
        if seg.bold {
            span = span.font_weight(FontWeight::BOLD);
        }
        if seg.dim {
            span = span.opacity(0.65);
        }
        row = row.child(span.child(seg.text));
    }
    row.into_any_element()
}

fn ansi_to_hsla(color: AnsiColor, theme: &Theme) -> Hsla {
    match color {
        AnsiColor::Black | AnsiColor::BrightBlack => theme.muted_foreground,
        AnsiColor::Red | AnsiColor::BrightRed => theme.danger,
        AnsiColor::Green | AnsiColor::BrightGreen => theme.success,
        AnsiColor::Yellow | AnsiColor::BrightYellow => theme.warning,
        AnsiColor::Blue | AnsiColor::BrightBlue => theme.info,
        AnsiColor::Magenta | AnsiColor::BrightMagenta => rgb(0xc678dd).into(),
        AnsiColor::Cyan | AnsiColor::BrightCyan => rgb(0x56b6c2).into(),
        AnsiColor::White | AnsiColor::BrightWhite => theme.foreground,
    }
}
