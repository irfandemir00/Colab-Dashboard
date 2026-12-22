// SPDX-License-Identifier: MIT
//! Launch screen and live workspace summary.
use super::*;
use crate::views::notebook::open_notebook_file_dialog;
use gpui::{Div, Hsla, ObjectFit, Pixels, StyledImage, img, rgb, rgba};
use gpui_component::Sizable;
use navigation::Page::Panel;

fn surface(cx: &App) -> Div {
    v_flex()
        .rounded(px(15.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
}

fn tile(glyph: &str, color: Hsla, size: f32) -> Div {
    h_flex()
        .flex_shrink_0()
        .size(px(size))
        .justify_center()
        .rounded(px(size * 0.3))
        .bg(color.opacity(0.12))
        .child(icon(glyph).with_size(px(size * 0.53)).text_color(color))
}

impl WorkspaceView {
    fn hero(&self, width: Pixels, cx: &Context<Self>) -> Div {
        let app = self.state.read(cx);
        let compact = width < px(880.);
        let height = (f32::from(width) * if compact { 0.28 } else { 0.19 }).clamp(190., 260.);
        let action = |id: &'static str, glyph: &str, title: &str, primary| {
            h_flex()
                .id(id)
                .cursor_pointer()
                .gap_2()
                .px_4()
                .h(px(38.))
                .rounded(px(9.))
                .border_1()
                .border_color(rgba(0xffffff39))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.))
                .bg(if primary {
                    rgba(0xffa65cff)
                } else {
                    rgba(0x252134df)
                })
                .text_color(rgb(if primary { 0x23150f } else { 0xffffff }))
                .hover(move |s| s.bg(rgb(if primary { 0xffbd88 } else { 0x49415b })))
                .child(icon(glyph).with_size(px(17.)))
                .child(app.t(title).to_owned())
        };
        h_flex()
            .relative()
            .overflow_hidden()
            .flex_shrink_0()
            .rounded(px(17.))
            .h(px(height))
            .bg(rgb(0x1c182c))
            .child(
                img(self.landscapes[usize::from(compact)].clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .rounded(px(17.)),
            )
            .child(
                v_flex()
                    .pl(px(if compact { 24. } else { 36. }))
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(if compact { 29. } else { 35. }))
                            .line_height(px(45.))
                            .text_color(rgb(0xfffcf8))
                            .font_weight(FontWeight::BOLD)
                            .child(app.t("desk.welcome").to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .text_color(rgb(0xe3dce9))
                            .max_w(px(if compact { 300. } else { 425. }))
                            .child(app.t("desk.intro").to_owned()),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .mt_4()
                            .child(action("start-book", "plus", "desk.start", true).on_click(
                                cx.listener(|view, _, window, cx| {
                                    view.notebook_state.update(cx, |nb, cx| nb.new_notebook(cx));
                                    view.navigate(Panel(NOTEBOOK_PANEL_NAME), window, cx);
                                }),
                            ))
                            .child(
                                action("open-book", "folder-open", "desk.open", false).on_click(
                                    cx.listener(|view, _, window, cx| {
                                        view.navigate(Panel(NOTEBOOK_PANEL_NAME), window, cx);
                                        open_notebook_file_dialog(view.notebook_state.clone(), cx);
                                    }),
                                ),
                            ),
                    ),
            )
    }

    fn stats(&self, compact: bool, cx: &Context<Self>) -> Div {
        let app = self.state.read(cx);
        let theme = cx.theme();
        let balance = if app.accounts.is_empty()
            || app.accounts.iter().any(|a| !app.usages.contains_key(&a.id))
        {
            "—".to_owned()
        } else {
            format!("{:.2}", app.total_ccu_balance())
        };
        let mut stats = h_flex()
            .items_stretch()
            .gap(px(if compact { 10. } else { 18. }))
            .flex_shrink_0();
        for (index, (glyph, key, value, color, panel)) in [
            (
                "users",
                "desk.connected",
                app.accounts.len().to_string(),
                theme.chart_3,
                ACCOUNTS_PANEL_NAME,
            ),
            (
                "cpu",
                "desk.active",
                app.sessions.len().to_string(),
                theme.chart_2,
                SESSIONS_PANEL_NAME,
            ),
            (
                "coins",
                "desk.balance",
                balance,
                theme.primary,
                TELEMETRY_PANEL_NAME,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            stats = stats.child(
                surface(cx)
                    .flex_1()
                    .min_w(px(0.))
                    .gap_2()
                    .p(px(if compact { 13. } else { 19. }))
                    .id(key)
                    .cursor_pointer()
                    .hover(move |s| s.border_color(color.opacity(0.65)))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.navigate(Panel(panel), window, cx)
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(tile(glyph, color, if compact { 29. } else { 34. }))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(if compact { 13. } else { 14. }))
                                    .text_color(theme.foreground.opacity(0.84))
                                    .child(app.t(key).to_owned()),
                            )
                            .when(!compact, |s| {
                                s.child(icon("arrow-up-right").text_color(theme.muted_foreground))
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(if compact { 24. } else { 29. }))
                                    .line_height(px(35.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(value),
                            )
                            .when(panel == TELEMETRY_PANEL_NAME, |s| {
                                s.child(
                                    div()
                                        .text_sm()
                                        .pt_2()
                                        .text_color(theme.muted_foreground)
                                        .child("CCU"),
                                )
                            }),
                    )
                    .with_animation(
                        ("summary-card", index),
                        Animation::new(Duration::from_millis(260 + index as u64 * 45))
                            .with_easing(ease_out_quint()),
                        |card, t| card.opacity(t).relative().top(px(12. * (1. - t))),
                    ),
            );
        }
        stats
    }

    fn section(&self, title: &str, glyph: &str, panel: &'static str, cx: &Context<Self>) -> Div {
        let app = self.state.read(cx);
        let theme = cx.theme();
        surface(cx).min_w(px(0.)).child(
            h_flex()
                .px_5()
                .h(px(50.))
                .gap_3()
                .flex_shrink_0()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    icon(glyph)
                        .with_size(px(18.))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child(app.t(title).to_owned()),
                )
                .child(
                    h_flex()
                        .id(panel)
                        .cursor_pointer()
                        .gap_1()
                        .text_size(px(13.))
                        .text_color(theme.muted_foreground)
                        .hover(|s| s.text_color(theme.primary))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.navigate(Panel(panel), window, cx)
                        }))
                        .child(app.t("desk.all").to_owned())
                        .child(icon("chevron-right").with_size(px(15.))),
                ),
        )
    }

    fn sessions(&self, cx: &Context<Self>) -> Div {
        let app = self.state.read(cx);
        let theme = cx.theme();
        let mut card = self
            .section("desk.sessions", "server", SESSIONS_PANEL_NAME, cx)
            .min_h(px(240.));
        if app.sessions.is_empty() {
            let hint = if app.accounts.is_empty() {
                "desk.guide"
            } else {
                "desk.launch"
            };
            return card.child(
                v_flex()
                    .flex_1()
                    .p_4()
                    .gap_2()
                    .items_center()
                    .justify_center()
                    .child(tile("cloud-moon", theme.chart_3, 48.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(app.t("desk.idle").to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme.muted_foreground)
                            .child(app.t(hint).to_owned()),
                    )
                    .child(
                        div().mt_1().child(
                            crate::views::style::launch_button("overview-launch", &self.state, cx)
                                .ghost()
                                .small(),
                        ),
                    ),
            );
        }
        for (ix, session) in app.sessions.iter().take(4).enumerate() {
            let endpoint = session.endpoint.clone();
            card = card.child(
                h_flex()
                    .id(("runtime", ix))
                    .cursor_pointer()
                    .gap_3()
                    .px_5()
                    .h(px(52.))
                    .text_sm()
                    .hover(|s| s.bg(theme.muted))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.state
                            .update(cx, |s, cx| s.select_session(endpoint.clone(), cx));
                        view.navigate(Panel(SESSIONS_PANEL_NAME), window, cx);
                    }))
                    .child(
                        div()
                            .text_color(theme.chart_2)
                            .child(session.accelerator.display_label()),
                    )
                    .child(div().flex_1().truncate().child(session.name.clone()))
                    .child(
                        div()
                            .max_w(gpui::relative(0.34))
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(session.account_label.clone()),
                    )
                    .child(icon("chevron-right").text_color(theme.muted_foreground)),
            );
        }
        card
    }

    fn log(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let app = self.state.read(cx);
        let mut card = self
            .section("desk.logs", "clock-3", ACTIVITY_PANEL_NAME, cx)
            .min_h(px(240.))
            .pb_2();
        if app.activity_log.is_empty() {
            card = card.child(
                div()
                    .p_5()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(app.t("activity.empty").to_owned()),
            );
        }
        for entry in app.activity_log.iter().rev().take(4) {
            let (glyph, color) = match entry.level {
                NoticeLevel::Info => ("circle-dot", theme.info),
                NoticeLevel::Success => ("check", theme.success),
                NoticeLevel::Warning => ("triangle-alert", theme.warning),
                NoticeLevel::Error => ("circle-alert", theme.danger),
            };
            card = card.child(
                h_flex()
                    .gap_3()
                    .px_5()
                    .pt_3()
                    .pb_1()
                    .child(tile(glyph, color, 28.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(13.))
                            .child(entry.message.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(entry.time.clone()),
                    ),
            );
        }
        card
    }

    pub(super) fn overview(&self, width: Pixels, cx: &Context<Self>) -> impl IntoElement + use<> {
        let compact = width < px(850.);
        let bottom = if compact {
            v_flex().child(self.sessions(cx)).child(self.log(cx))
        } else {
            h_flex()
                .items_stretch()
                .child(self.sessions(cx).flex_1())
                .child(self.log(cx).flex_1())
        };
        let gap = px(if compact { 14. } else { 16. });
        let app = self.state.read(cx);
        let theme = cx.theme();
        let mut books = self
            .section("desk.inbox", "book-open", NOTEBOOK_PANEL_NAME, cx)
            .flex_shrink_0();
        for (ix, doc) in self.notebook_state.read(cx).tabs.iter().enumerate() {
            books = books.child(
                h_flex()
                    .id(("resume", ix))
                    .cursor_pointer()
                    .gap_3()
                    .px_5()
                    .h(px(49.))
                    .rounded(px(12.))
                    .hover(|s| s.bg(theme.muted))
                    .text_sm()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.notebook_state
                            .update(cx, |nb, cx| nb.select_tab(ix, cx));
                        view.navigate(Panel(NOTEBOOK_PANEL_NAME), window, cx);
                    }))
                    .child(icon("file-code").text_color(theme.primary))
                    .child(
                        div()
                            .max_w(gpui::relative(0.55))
                            .truncate()
                            .child(doc.title.clone()),
                    )
                    .when(doc.dirty, |s| {
                        s.child(div().size(px(7.)).rounded_full().bg(theme.primary))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{} {}", doc.cells.len(), app.t("desk.cells"))),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(theme.primary)
                            .child(app.t("desk.resume").to_owned()),
                    )
                    .child(icon("arrow-right").text_color(theme.primary)),
            );
        }
        v_flex()
            .size_full()
            .id("dashboard")
            .overflow_y_scroll()
            .items_center()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(1420.))
                    .flex_shrink_0()
                    .px(px(if compact { 16. } else { 28. }))
                    .py(px(if compact { 16. } else { 22. }))
                    .gap(gap)
                    .child(self.hero(width, cx))
                    .child(self.stats(compact, cx))
                    .child(bottom.gap(gap).flex_shrink_0())
                    .child(books),
            )
    }
}
