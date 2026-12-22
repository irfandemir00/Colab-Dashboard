// SPDX-License-Identifier: MIT
//! The single-tool pages and the studio share the same live panel entities.
use super::*;
use gpui::{AnyView, Pixels, img};
use gpui_component::{Sizable, tooltip::Tooltip};

#[derive(Copy, Clone, PartialEq, Eq)]
pub(super) enum Page {
    Home,
    Studio,
    Panel(&'static str),
}

use Page::{Home, Panel, Studio};
const LINKS: [(Page, &str, &str); 11] = [
    (Home, "layout-dashboard", "desk.home"),
    (Studio, "panels-top-left", "desk.studio"),
    (Panel(NOTEBOOK_PANEL_NAME), "book-open", "desk.notebook"),
    (Panel(ACCOUNTS_PANEL_NAME), "users", "desk.accounts"),
    (Panel(SESSIONS_PANEL_NAME), "cpu", "desk.sessions"),
    (Panel(TELEMETRY_PANEL_NAME), "activity", "desk.metrics"),
    (Panel(FILES_PANEL_NAME), "folder", "desk.files"),
    (Panel(TERMINAL_PANEL_NAME), "square-terminal", "Terminal"),
    (Panel(PACKAGES_PANEL_NAME), "package", "desk.packages"),
    (Panel(ACTIVITY_PANEL_NAME), "clock-3", "desk.activity"),
    (
        Panel(INSPECTOR_PANEL_NAME),
        "sliders-horizontal",
        "desk.inspector",
    ),
];

impl WorkspaceView {
    pub(super) fn panel_view(&self, name: &str, cx: &App) -> Option<AnyView> {
        let area = self.dock_area.read(cx);
        [
            DockPlacement::Center,
            DockPlacement::Left,
            DockPlacement::Right,
            DockPlacement::Bottom,
        ]
        .into_iter()
        .filter_map(|side| area.layout(side))
        .flat_map(|layout| layout.panels())
        .filter_map(|id| area.panel(id))
        .find(|panel| panel.panel_name(cx) == name)
        .map(|panel| panel.view())
    }

    pub(super) fn navigate(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != page {
            self.page_revision = self.page_revision.wrapping_add(1);
            self.page = page;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn sidebar(&self, compact: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let app = self.state.read(cx);
        let theme = cx.theme();
        let (status, dot) = match app.snapshot.status {
            ConnectionStatus::Connected => ("status.connected", theme.success),
            ConnectionStatus::Connecting => ("status.connecting", theme.warning),
            ConnectionStatus::Failed(_) => ("status.disconnected", theme.danger),
        };
        let mut links = v_flex().gap_1().px_3().py_3();
        for (i, (page, glyph, key)) in LINKS.into_iter().enumerate() {
            let active = page == self.page;
            let label = app.t(key).to_owned();
            if i == 3 || i == 6 {
                let group = if i == 3 { "desk.compute" } else { "desk.tools" };
                links = links.child(if compact {
                    div().h(px(1.)).bg(theme.border).my_2()
                } else {
                    div()
                        .pl_3()
                        .mt_4()
                        .mb_1()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(app.t(group).to_owned())
                });
            }
            if i == 9 {
                links = links
                    .child(div().flex_1().min_h(px(10.)))
                    .child(div().h(px(1.)).bg(theme.border).mb_2());
            }
            let tint = if active {
                theme.primary
            } else {
                theme.muted_foreground
            };
            links = links.child(
                h_flex()
                    .id(key)
                    .cursor_pointer()
                    .h(px(40.))
                    .flex_shrink_0()
                    .rounded(px(9.))
                    .px_3()
                    .gap_3()
                    .text_size(px(14.))
                    .text_color(if active {
                        theme.primary
                    } else {
                        theme.foreground.opacity(0.85)
                    })
                    .when(active, |s| {
                        s.bg(theme.accent).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |s| {
                        s.hover(|s| s.bg(theme.muted).text_color(theme.foreground))
                    })
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.navigate(page, window, cx)),
                    )
                    .child(icon(glyph).with_size(px(18.)).text_color(tint))
                    .when(!compact, |s| s.child(label.clone()))
                    .when(compact, |s| {
                        s.justify_center().tooltip(move |window, cx| {
                            Tooltip::new(label.clone()).build(window, cx)
                        })
                    })
                    .when(
                        !compact && page == Panel(SESSIONS_PANEL_NAME) && !app.sessions.is_empty(),
                        |s| {
                            s.child(div().flex_1()).child(
                                div()
                                    .text_xs()
                                    .text_color(theme.success)
                                    .child(app.sessions.len().to_string()),
                            )
                        },
                    ),
            );
        }
        let tooltip = app.t(status).to_owned();
        v_flex()
            .flex_shrink_0()
            .w(px(if compact { 68. } else { 222. }))
            .bg(theme.secondary)
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .id("brand")
                    .cursor_pointer()
                    .h(px(70.))
                    .flex_shrink_0()
                    .gap_2()
                    .on_click(cx.listener(|view, _, window, cx| view.navigate(Home, window, cx)))
                    .child(img(self.logo.clone()).size(px(36.)))
                    .when(compact, |s| s.justify_center())
                    .when(!compact, |s| {
                        s.pl_5().child(
                            div()
                                .text_size(px(17.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(app.t("app.title").to_owned()),
                        )
                    }),
            )
            .child(
                links
                    .flex_1()
                    .min_h(px(0.))
                    .id("navigation")
                    .overflow_y_scroll(),
            )
            .child(
                h_flex()
                    .id("connection")
                    .h(px(58.))
                    .flex_shrink_0()
                    .gap_2()
                    .px_5()
                    .cursor_pointer()
                    .border_t_1()
                    .border_color(theme.border)
                    .hover(|s| s.bg(theme.muted))
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.navigate(Panel(INSPECTOR_PANEL_NAME), window, cx)
                    }))
                    .child(
                        div()
                            .rounded_full()
                            .bg(dot.opacity(0.15))
                            .p(px(4.))
                            .child(div().size(px(7.)).bg(dot).rounded_full()),
                    )
                    .when(compact, |s| {
                        s.justify_center().tooltip(move |window, cx| {
                            Tooltip::new(tooltip.clone()).build(window, cx)
                        })
                    })
                    .when(!compact, |s| {
                        s.text_xs()
                            .child(app.t(status).to_owned())
                            .child(div().flex_1())
                            .when_some(app.snapshot.latency_ms, |s, ms| {
                                s.child(
                                    div()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("{ms} ms")),
                                )
                            })
                    }),
            )
    }

    pub(super) fn render_top_bar(
        &self,
        width: Pixels,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let app = self.state.read(cx);
        let tr = |k| app.t(k).to_owned();
        let name = LINKS
            .iter()
            .find(|link| link.0 == self.page)
            .map_or("desk.home", |link| link.2);
        let can_collapse = width >= px(1000.) && self.page != Studio;
        let search = width >= px(900.) && (!can_collapse || self.collapsed || width >= px(1080.));
        let refresh = self.state.clone();
        let lang = self.state.clone();
        let mode = self.state.clone();
        h_flex()
            .w_full()
            .h(px(70.))
            .flex_shrink_0()
            .gap_2()
            .px(px(if search { 28. } else { 14. }))
            .border_b_1()
            .border_color(theme.border)
            .when(can_collapse, |s| {
                s.child(
                    Button::new("collapse")
                        .ghost()
                        .icon(icon("panel-left"))
                        .tooltip(tr("desk.collapse"))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.collapsed = !view.collapsed;
                            cx.notify();
                        })),
                )
                .child(div().w(px(1.)).h(px(19.)).bg(theme.border).mr_2())
            })
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(tr(name))
                    .with_animation(
                        ("title-entry", self.page_revision),
                        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                        |title, t| title.relative().left(px(7. * (1. - t))).opacity(t),
                    ),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .id("search")
                    .cursor_pointer()
                    .gap_2()
                    .px_3()
                    .h(px(35.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .text_color(theme.muted_foreground)
                    .text_sm()
                    .hover(|s| s.border_color(theme.primary))
                    .on_click(cx.listener(|view, _, window, cx| view.open_palette(window, cx)))
                    .child(icon("search"))
                    .when(search, |s| {
                        s.w(px(if width >= px(1180.) { 268. } else { 186. }))
                            .child(div().flex_1().truncate().child(tr("desk.search")))
                            .child(
                                div()
                                    .rounded(px(5.))
                                    .bg(theme.muted)
                                    .text_xs()
                                    .px_2()
                                    .py(px(2.))
                                    .child("Ctrl K"),
                            )
                    }),
            )
            .child(
                Button::new("toolbar-refresh")
                    .ghost()
                    .icon(icon("refresh-cw"))
                    .tooltip(tr(if app.refreshing {
                        "toolbar.refreshing"
                    } else {
                        "toolbar.refresh"
                    }))
                    .disabled(app.refreshing)
                    .on_click(move |_, _, cx| {
                        refresh.update(cx, |s, cx| s.trigger_probe_and_refresh(cx))
                    }),
            )
            .child(
                Button::new("toolbar-theme")
                    .ghost()
                    .icon(icon(if theme.mode.is_dark() { "sun" } else { "moon" }))
                    .tooltip(tr(if theme.mode.is_dark() {
                        "toolbar.light_mode"
                    } else {
                        "toolbar.dark_mode"
                    }))
                    .on_click(move |_, window, cx| {
                        mode.update(cx, |s, cx| s.toggle_theme(window, cx))
                    }),
            )
            .child(
                Button::new("toolbar-lang")
                    .ghost()
                    .label(app.language().short_code())
                    .tooltip(tr("palette.cmd_toggle_lang"))
                    .on_click(move |_, _, cx| lang.update(cx, |s, cx| s.toggle_language(cx))),
            )
            .child(div().h(px(20.)).w(px(1.)).bg(theme.border).mr_2())
            .child(crate::views::style::launch_button(
                "toolbar-launch",
                &self.state,
                cx,
            ))
    }
}
