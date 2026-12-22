// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Live Hardware Telemetry, Compute Unit cost band, and Idle Auto-Stop panel.
//!
//! Renders GPU utilization %, VRAM usage, GPU temperature, System RAM, and
//! `/content` disk cards alongside real-time `gpui_component::chart::AreaChart`
//! time-series backed by the fixed-size ring buffer in [`colab_core::TelemetryStore`].

use colab_core::estimated_remaining_hours;
use colab_protocol::{TelemetrySampleEvent, TelemetrySource};
use gpui::prelude::FluentBuilder;
use gpui::{Animation, AnimationExt, pulsating_between};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::chart::AreaChart;
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::{ActiveTheme, h_flex, v_flex};
use std::time::Duration;

use crate::app_state::AppState;
use crate::app_state::telemetry::now_epoch_ms;

/// Stable panel registry identifier for [`TelemetryPanel`].
pub const TELEMETRY_PANEL_NAME: &str = "TelemetryPanel";

/// Compact chart point projected from a ring buffer sample for `AreaChart`.
#[derive(Clone)]
struct ChartSamplePoint {
    label: SharedString,
    gpu_util: f64,
    temp_c: f64,
    vram_gb: f64,
    ram_gb: f64,
}

/// Dockable live hardware telemetry and cost-protection control panel.
pub struct TelemetryPanel {
    state: Entity<AppState>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl TelemetryPanel {
    /// Creates a new [`TelemetryPanel`] observing central [`AppState`].
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    fn format_countdown(secs: u64) -> String {
        let mins = secs / 60;
        let rem = secs % 60;
        format!("{mins:02}:{rem:02}")
    }

    fn format_sample_label(timestamp_ms: u64) -> SharedString {
        let total_secs = (timestamp_ms / 1000) % 86_400;
        let hours = total_secs / 3600;
        let mins = (total_secs % 3600) / 60;
        let secs = total_secs % 60;
        SharedString::from(format!("{hours:02}:{mins:02}:{secs:02}"))
    }

    fn render_metric_card(
        label: String,
        value: String,
        sublabel: String,
        pct: Option<f64>,
        accent: Hsla,
        alert_border: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let border = if alert_border {
            theme.danger
        } else {
            theme.border
        };
        let clamped_pct = pct.map(|p| p.clamp(0.0, 100.0) as f32).unwrap_or(0.0);

        v_flex()
            .flex_1()
            .min_w(px(160.0))
            .p_3()
            .gap_2()
            .rounded(px(8.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(border)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(div().text_lg().text_color(theme.foreground).child(value))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(sublabel),
            )
            .child(
                div()
                    .w_full()
                    .h(px(6.0))
                    .rounded(px(3.0))
                    .bg(theme.background)
                    .child(
                        div()
                            .h_full()
                            .rounded(px(3.0))
                            .bg(accent)
                            .w(gpui::relative(clamped_pct / 100.0)),
                    ),
            )
    }

    fn render_ccu_summary_band(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);
        let band_title = app.t("telemetry.ccu_band_title").to_owned();
        let remaining_label = app.t("telemetry.ccu_remaining").to_owned();
        let no_burn_label = app.t("telemetry.ccu_no_burn").to_owned();
        let hours_suffix = app.t("telemetry.ccu_hours_suffix").to_owned();
        let per_hr = app.t("accounts.per_hour_suffix").to_owned();

        let mut cards = h_flex().w_full().flex_wrap().gap_2();
        for acct in &app.accounts {
            let usage = app.usages.get(&acct.id);
            let (bal_str, rate_str, rem_str) = if let Some(u) = usage {
                let rem = match estimated_remaining_hours(
                    u.paid_compute_units_balance,
                    u.consumption_rate_hourly,
                ) {
                    Some(hrs) => format!("~{hrs:.1} {hours_suffix}"),
                    None => no_burn_label.clone(),
                };
                (
                    format!("{:.2} CCU", u.paid_compute_units_balance),
                    format!("{:.2} CCU{per_hr}", u.consumption_rate_hourly),
                    rem,
                )
            } else {
                ("—".to_owned(), "—".to_owned(), "—".to_owned())
            };

            cards = cards.child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_4()
                    .items_center()
                    .rounded(px(6.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(acct.label.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{bal_str}  ·  {rate_str}")),
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(theme.secondary)
                            .text_xs()
                            .text_color(theme.primary)
                            .child(format!("{remaining_label}: {rem_str}")),
                    ),
            );
        }

        v_flex()
            .w_full()
            .p_3()
            .gap_2()
            .rounded(px(8.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(band_title),
            )
            .child(cards)
    }

    fn render_controls_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);

        let interval = app.settings.telemetry_interval_secs;
        let autostop_on = app.idle_guard.enabled;
        let autostop_mins = app.idle_guard.global_timeout_mins;
        let toasts_on = app.settings.notifications_enabled;

        let interval_label = app.t("telemetry.interval_label").to_owned();
        let autostop_label = if autostop_on {
            app.t("telemetry.autostop_on").to_owned()
        } else {
            app.t("telemetry.autostop_off").to_owned()
        };
        let toasts_label = if toasts_on {
            app.t("telemetry.notifications_on").to_owned()
        } else {
            app.t("telemetry.notifications_off").to_owned()
        };

        let mut poll_group = h_flex().items_center().gap_1().child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("{interval_label}:")),
        );
        for secs in [2_u8, 3, 5] {
            let state_ref = self.state.clone();
            let mut btn = Button::new(("telemetry-poll", usize::from(secs)))
                .label(format!("{secs}s"))
                .on_click(move |_, _, cx| {
                    state_ref.update(cx, |s, cx| s.set_telemetry_interval(secs, cx));
                });
            if interval == secs {
                btn = btn.primary();
            }
            poll_group = poll_group.child(btn);
        }

        let state_toggle_stop = self.state.clone();
        let mut autostop_btn = Button::new("telemetry-toggle-autostop")
            .label(autostop_label)
            .on_click(move |_, _, cx| {
                state_toggle_stop.update(cx, |s, cx| s.toggle_idle_autostop(cx));
            });
        if autostop_on {
            autostop_btn = autostop_btn.primary();
        }

        let mut mins_group = h_flex().items_center().gap_1().child(autostop_btn);
        for mins in [15_u32, 30, 60] {
            let state_ref = self.state.clone();
            let mut btn = Button::new(("autostop-mins", mins as usize))
                .label(format!("{mins}m"))
                .on_click(move |_, _, cx| {
                    state_ref.update(cx, |s, cx| s.set_idle_autostop_minutes(mins, cx));
                });
            if autostop_on && autostop_mins == mins {
                btn = btn.primary();
            }
            mins_group = mins_group.child(btn);
        }

        let state_toast = self.state.clone();
        let mut toast_btn = Button::new("telemetry-toggle-toasts")
            .label(toasts_label)
            .on_click(move |_, _, cx| {
                state_toast.update(cx, |s, cx| s.toggle_notifications(cx));
            });
        if toasts_on {
            toast_btn = toast_btn.primary();
        }

        h_flex()
            .w_full()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_2()
            .p_3()
            .rounded(px(8.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(poll_group)
            .child(mins_group)
            .child(toast_btn)
    }

    fn render_charts(
        &self,
        points: Vec<ChartSamplePoint>,
        max_mem_gb: f64,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);
        let gpu_chart_title = app.t("telemetry.chart_gpu_title").to_owned();
        let mem_chart_title = app.t("telemetry.chart_mem_title").to_owned();
        let samples_suffix = app.t("telemetry.samples_count").to_owned();
        let sample_count = points.len();

        let gpu_stroke = theme.primary;
        let temp_stroke = theme.warning;
        let vram_stroke = theme.info;
        let ram_stroke = theme.success;

        let gpu_chart = AreaChart::new(points.clone())
            .id("telemetry-gpu-temp-chart")
            .x(|p| p.label.clone())
            .y(|p| p.gpu_util)
            .name("GPU %")
            .stroke(gpu_stroke)
            .fill(gpu_stroke.opacity(0.22))
            .y(|p| p.temp_c)
            .name("Temp °C")
            .stroke(temp_stroke)
            .fill(temp_stroke.opacity(0.14))
            .y_domain(0.0, 100.0)
            .natural()
            .grid(true)
            .y_axis(true)
            .x_axis(true)
            .appear(false);

        let mem_chart = AreaChart::new(points)
            .id("telemetry-vram-ram-chart")
            .x(|p| p.label.clone())
            .y(|p| p.vram_gb)
            .name("VRAM GB")
            .stroke(vram_stroke)
            .fill(vram_stroke.opacity(0.22))
            .y(|p| p.ram_gb)
            .name("RAM GB")
            .stroke(ram_stroke)
            .fill(ram_stroke.opacity(0.16))
            .y_domain(0.0, max_mem_gb.max(4.0))
            .natural()
            .grid(true)
            .y_axis(true)
            .x_axis(true)
            .appear(false);

        h_flex()
            .w_full()
            .gap_3()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(280.0))
                    .p_3()
                    .gap_2()
                    .rounded(px(8.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(gpu_chart_title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{sample_count} {samples_suffix}")),
                            ),
                    )
                    .child(div().w_full().h(px(190.0)).child(gpu_chart)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(280.0))
                    .p_3()
                    .gap_2()
                    .rounded(px(8.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(mem_chart_title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{sample_count} {samples_suffix}")),
                            ),
                    )
                    .child(div().w_full().h(px(190.0)).child(mem_chart)),
            )
    }

    fn render_sample_cards(
        &self,
        latest: &TelemetrySampleEvent,
        vram_threshold: f64,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);

        let gpu_label = app.t("telemetry.gpu_util").to_owned();
        let vram_label = app.t("telemetry.vram").to_owned();
        let temp_label = app.t("telemetry.temp").to_owned();
        let ram_label = app.t("telemetry.ram").to_owned();
        let disk_label = app.t("telemetry.disk").to_owned();
        let cpu_na = app.t("telemetry.cpu_only_na").to_owned();

        let gpu_val = latest
            .gpu_util_pct
            .map_or_else(|| cpu_na.clone(), |v| format!("{v:.0}%"));
        let gpu_sub = latest.gpu_name.clone().unwrap_or_else(|| cpu_na.clone());

        let vram_pct = latest.vram_usage_pct();
        let vram_alert = vram_pct.is_some_and(|p| p >= vram_threshold);
        let (vram_val, vram_sub) = match (latest.vram_used_mb, latest.vram_total_mb) {
            (Some(used), Some(total)) => (
                format!("{:.1} / {:.1} GB", used / 1024.0, total / 1024.0),
                format!("{:.0}%", vram_pct.unwrap_or(0.0)),
            ),
            _ => (cpu_na.clone(), "—".to_owned()),
        };

        let temp_val = latest
            .temp_c
            .map_or_else(|| cpu_na.clone(), |t| format!("{t:.0} °C"));
        let temp_pct = latest.temp_c.map(|t| (t / 100.0 * 100.0).clamp(0.0, 100.0));
        let temp_accent = if latest.temp_c.is_some_and(|t| t >= 82.0) {
            theme.danger
        } else {
            theme.warning
        };

        let ram_pct = latest.ram_usage_pct();
        let ram_val = format!(
            "{:.1} / {:.1} GB",
            latest.ram_used_mb / 1024.0,
            latest.ram_total_mb / 1024.0
        );
        let ram_sub = format!("{ram_pct:.0}%");

        let disk_pct = latest.disk_usage_pct();
        let disk_val = format!(
            "{:.1} / {:.1} GB",
            latest.disk_used_gb, latest.disk_total_gb
        );
        let disk_sub = format!("{disk_pct:.0}%");

        h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .child(Self::render_metric_card(
                gpu_label,
                gpu_val,
                gpu_sub,
                latest.gpu_util_pct,
                theme.primary,
                false,
                cx,
            ))
            .child(Self::render_metric_card(
                vram_label,
                vram_val,
                vram_sub,
                vram_pct,
                if vram_alert { theme.danger } else { theme.info },
                vram_alert,
                cx,
            ))
            .child(Self::render_metric_card(
                temp_label,
                temp_val,
                latest.source.display_label().to_owned(),
                temp_pct,
                temp_accent,
                latest.temp_c.is_some_and(|t| t >= 85.0),
                cx,
            ))
            .child(Self::render_metric_card(
                ram_label,
                ram_val,
                ram_sub,
                Some(ram_pct),
                theme.success,
                ram_pct >= 95.0,
                cx,
            ))
            .child(Self::render_metric_card(
                disk_label,
                disk_val,
                disk_sub,
                Some(disk_pct),
                theme.primary,
                disk_pct >= 95.0,
                cx,
            ))
    }
}

impl EventEmitter<PanelEvent> for TelemetryPanel {}

impl Focusable for TelemetryPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for TelemetryPanel {
    fn panel_name(&self) -> &'static str {
        TELEMETRY_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for TelemetryPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.state.read(cx).t("panel.telemetry").to_owned()
    }
}

impl Render for TelemetryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let app = self.state.read(cx);

        let no_session_title = app.t("telemetry.no_session_title").to_owned();
        let no_session_desc = app.t("telemetry.no_session_desc").to_owned();
        let waiting_sample = app
            .t(if app.telemetry_delayed {
                "telemetry.slow_sample"
            } else {
                "telemetry.waiting_sample"
            })
            .to_owned();
        let source_label = app.t("telemetry.source_label").to_owned();
        let countdown_label = app.t("telemetry.autostop_countdown").to_owned();
        let busy_label = app.t("telemetry.autostop_busy").to_owned();
        let exempt_label = app.t("telemetry.autostop_exempt").to_owned();
        let global_label = app.t("telemetry.autostop_global").to_owned();

        let selected = app.selected_session().cloned();
        let vram_threshold = f64::from(app.settings.vram_alert_threshold_pct);
        let now_ms = now_epoch_ms();

        let controls_bar = self.render_controls_bar(cx);
        let ccu_band = self.render_ccu_summary_band(cx);

        let mut root = v_flex()
            .id("telemetry-scroll")
            .overflow_y_scroll()
            .size_full()
            .p_3()
            .gap_3()
            .bg(theme.background)
            .child(controls_bar)
            .child(ccu_band);

        let Some(sess) = selected else {
            return root.child(
                crate::views::style::runtime_prompt(
                    &self.state,
                    "activity",
                    no_session_title,
                    no_session_desc,
                    cx,
                )
                .min_h(px(285.)),
            );
        };

        let remaining = app.idle_guard.remaining_secs(&sess.endpoint, now_ms);
        let effective_mins = app.idle_guard.effective_timeout_mins(&sess.endpoint);
        let history = app
            .active_telemetry_target
            .as_ref()
            .and_then(|(account, target)| app.telemetry.history(account, target));
        let latest = history.and_then(|ring| ring.latest()).cloned();

        let mut points: Vec<ChartSamplePoint> = Vec::new();
        let mut max_mem_gb = 4.0_f64;
        if let Some(ring) = history {
            for sample in ring.iter() {
                let vram_gb = sample.vram_used_mb.unwrap_or(0.0) / 1024.0;
                let ram_gb = sample.ram_used_mb / 1024.0;
                if let Some(total) = sample.vram_total_mb {
                    max_mem_gb = max_mem_gb.max(total / 1024.0);
                }
                max_mem_gb = max_mem_gb.max(sample.ram_total_mb / 1024.0);
                points.push(ChartSamplePoint {
                    label: Self::format_sample_label(sample.timestamp_ms),
                    gpu_util: sample.gpu_util_pct.unwrap_or(0.0),
                    temp_c: sample.temp_c.unwrap_or(0.0),
                    vram_gb,
                    ram_gb,
                });
            }
        }

        let countdown_text = match (effective_mins, remaining) {
            (None, _) => exempt_label.clone(),
            (Some(_), None) => busy_label,
            (Some(_), Some(secs)) => format!("{countdown_label}: {}", Self::format_countdown(secs)),
        };

        let channel_badge = latest.as_ref().map(|s| {
            let color = match s.source {
                TelemetrySource::Ssh => theme.success,
                TelemetrySource::Kernel => theme.warning,
            };
            (s.source.display_label().to_owned(), color)
        });

        let endpoint_toggle = sess.endpoint.clone();
        let state_exempt = self.state.clone();
        let exempt_btn_label = if effective_mins.is_some() {
            exempt_label
        } else {
            global_label
        };

        let session_header = h_flex()
            .flex_wrap()
            .gap_2()
            .w_full()
            .justify_between()
            .items_center()
            .px_3()
            .py_2()
            .rounded(px(8.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().text_color(theme.foreground).child(format!(
                        "{} · {} ({})",
                        sess.name,
                        sess.accelerator.display_label(),
                        sess.account_label
                    )))
                    .when_some(channel_badge, |row, (text, color)| {
                        row.child(
                            div()
                                .px_2()
                                .py(px(2.0))
                                .rounded(px(999.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(color)
                                .text_xs()
                                .text_color(color)
                                .child(format!("{source_label}: {text}")),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.warning)
                            .child(countdown_text),
                    )
                    .child(
                        Button::new("telemetry-session-exempt")
                            .label(exempt_btn_label)
                            .on_click(move |_, _, cx| {
                                state_exempt.update(cx, |s, cx| {
                                    s.toggle_session_autostop_exempt(endpoint_toggle.clone(), cx);
                                });
                            }),
                    ),
            );

        root = root.child(session_header);

        if let Some(ref sample) = latest {
            if app.telemetry_delayed {
                root = root.child(
                    div()
                        .text_sm()
                        .text_color(theme.warning)
                        .child(waiting_sample),
                );
            }
            root = root
                .child(self.render_sample_cards(sample, vram_threshold, cx))
                .child(self.render_charts(points, max_mem_gb, cx));
        } else {
            root = root.child(
                v_flex()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .p_6()
                    .rounded(px(8.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .gap_3()
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_full()
                            .bg(theme.primary)
                            .with_animation(
                                "telemetry-pulse",
                                Animation::new(Duration::from_millis(1400))
                                    .repeat()
                                    .with_max_fps(24.)
                                    .with_easing(pulsating_between(0.4, 1.0)),
                                |dot, t| dot.opacity(t),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(waiting_sample),
                    ),
            );
        }

        root
    }
}
