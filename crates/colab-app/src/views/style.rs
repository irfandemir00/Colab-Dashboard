// SPDX-License-Identifier: MIT
//! Shared surface and interaction colors for the shell, docks and dialogs.
use super::modals::{open_add_account_dialog, open_new_session_dialog};
use crate::app_state::AppState;
use gpui::{App, Entity, px, rgb};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
};
use gpui_component::{Icon, Theme};

pub fn launch_button(id: &'static str, state: &Entity<AppState>, cx: &App) -> Button {
    let app = state.read(cx);
    let connect = app.accounts.is_empty();
    let target = state.clone();
    Button::new(id)
        .primary()
        .icon(icon(if connect { "user-plus" } else { "plus" }))
        .label(
            app.t(if connect {
                "desk.add"
            } else {
                "toolbar.new_session"
            })
            .to_owned(),
        )
        .disabled(app.busy_action)
        .on_click(move |_, window, cx| {
            if connect {
                open_add_account_dialog(target.clone(), window, cx);
            } else {
                open_new_session_dialog(target.clone(), window, cx);
            }
        })
}

/// Show the next available action even if no runtime has been selected yet.
pub fn runtime_prompt(
    state: &Entity<AppState>,
    glyph: &str,
    title: String,
    description: String,
    cx: &App,
) -> gpui::Div {
    use gpui::{FontWeight, ParentElement, Styled, div};
    use gpui_component::{ActiveTheme, Sizable, h_flex, v_flex};
    let app = state.read(cx);
    let theme = cx.theme();
    let button = if let Some(session) = app.sessions.first() {
        let endpoint = session.endpoint.clone();
        let target = state.clone();
        Button::new("select-runtime")
            .primary()
            .icon(icon("cpu"))
            .label(format!("{} · {}", app.t("desk.select"), session.name))
            .on_click(move |_, _, cx| {
                target.update(cx, |s, cx| s.select_session(endpoint.clone(), cx))
            })
    } else {
        launch_button("connect-runtime", state, cx)
    };
    v_flex()
        .size_full()
        .justify_center()
        .items_center()
        .bg(theme.background)
        .p_3()
        .child(
            v_flex()
                .w_full()
                .max_w(px(490.))
                .p_4()
                .gap_2()
                .items_center()
                .text_center()
                .rounded(px(16.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.secondary)
                .child(
                    h_flex()
                        .size(px(48.))
                        .rounded(px(15.))
                        .justify_center()
                        .bg(theme.accent)
                        .child(icon(glyph).with_size(px(24.)).text_color(theme.primary)),
                )
                .child(
                    div()
                        .text_size(px(17.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(description),
                )
                .child(div().mt_2().child(button)),
        )
}

pub fn icon(name: &str) -> Icon {
    Icon::empty().path(format!("icons/{name}.svg"))
}

pub fn apply(cx: &mut App) {
    Theme::update(cx, |theme| {
        let dark = theme.mode.is_dark();
        let pair = |night, day| rgb(if dark { night } else { day }).into();
        theme.radius = px(8.);
        theme.radius_lg = px(14.);
        let c = &mut theme.colors;
        c.background = pair(0x101114, 0xf5f5f7);
        c.foreground = pair(0xf6f5f7, 0x1c1c24);
        c.secondary = pair(0x191a1f, 0xffffff);
        c.secondary_foreground = c.foreground;
        c.border = pair(0x303137, 0xe1e1e7);
        c.muted = pair(0x24252c, 0xf0eff3);
        c.muted_foreground = pair(0xaaaab7, 0x646473);
        c.accent = pair(0x392a21, 0xffecde);
        c.accent_foreground = c.foreground;
        c.primary = pair(0xffa65c, 0xb94b09);
        c.primary_hover = pair(0xffba81, 0x9f420a);
        c.primary_active = pair(0xff9343, 0x87370a);
        c.primary_foreground = pair(0x24160e, 0xffffff);
        c.button_primary = c.primary;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;
        c.button_primary_foreground = c.primary_foreground;
        c.button = c.secondary;
        c.button_foreground = c.foreground;
        c.button_hover = c.muted;
        c.button_active = c.accent;
        c.ring = c.primary;
        c.caret = c.primary;
        c.tab_bar = c.secondary;
        c.tab = c.secondary;
        c.tab_active = c.accent;
        c.tab_active_foreground = c.primary;
        c.tab_foreground = c.muted_foreground;
        c.popover = c.secondary;
        c.popover_foreground = c.foreground;
        c.chart_1 = c.primary;
        c.chart_2 = pair(0x59d9b1, 0x08765c);
        c.chart_3 = pair(0xb39aff, 0x7251c0);
        c.success = c.chart_2;
        c.info = pair(0x83baff, 0x225db3);
        c.warning = pair(0xffc267, 0x965600);
        c.selection = c.primary.opacity(0.24);
        c.input = c.border;
    });
}
