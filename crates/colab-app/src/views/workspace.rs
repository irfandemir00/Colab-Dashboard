// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Primary GPUI desktop studio workspace combining the top toolbar,
//! flexible `DockArea` panel layout with disk persistence, and `Ctrl+K` palette.

mod horizon;
mod navigation;
mod overview;
use super::style::icon;
use gpui::{
    Animation, AnimationExt, FontWeight, StatefulInteractiveElement, ease_out_quint,
    prelude::FluentBuilder,
};
use navigation::Page;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Subscription, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::dock::{
    DockArea, DockAreaState, DockEvent, DockLayout, DockPlacement, DockSkin, panel_handle,
    register_panel,
};
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};
use tracing::warn;

use crate::app_state::{AppState, NoticeLevel};
use crate::bridge::ConnectionStatus;
use crate::commands::{LayoutResetHandler, OpenCommandPalette, open_command_palette};
use crate::notebook_state::NotebookState;
use crate::tray::TrayEvent;
use crate::views::accounts::{ACCOUNTS_PANEL_NAME, AccountsPanel};
use crate::views::activity::{ACTIVITY_PANEL_NAME, ActivityPanel};
use crate::views::files::{FILES_PANEL_NAME, FilesPanel};
use crate::views::inspector::{INSPECTOR_PANEL_NAME, InspectorPanel};
use crate::views::modals::open_close_guard_dialog;
use crate::views::notebook::{NOTEBOOK_PANEL_NAME, NotebookPanel};
use crate::views::packages::{PACKAGES_PANEL_NAME, PackagesPanel};
use crate::views::sessions::{SESSIONS_PANEL_NAME, SessionsPanel};
use crate::views::telemetry::{TELEMETRY_PANEL_NAME, TelemetryPanel};
use crate::views::terminal::{TERMINAL_PANEL_NAME, TerminalPanel};

/// Persisted dock layout schema version.
const DOCK_LAYOUT_VERSION: usize = 4;

/// Top-level desktop studio shell owning the reactive [`AppState`] and [`DockArea`].
pub struct WorkspaceView {
    page: Page,
    page_revision: usize,
    focus: gpui::FocusHandle,
    collapsed: bool,
    logo: std::sync::Arc<gpui::Image>,
    landscapes: [std::sync::Arc<gpui::RenderImage>; 2],
    state: Entity<AppState>,
    notebook_state: Entity<NotebookState>,
    dock_area: Entity<DockArea>,
    _dock_skin: Rc<DockSkin>,
    _subscriptions: Vec<Subscription>,
}

impl WorkspaceView {
    /// Initializes the studio workspace, registers all dockable panels, restores
    /// any saved layout from disk, and subscribes to layout change events.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(AppState::new);
        let notebook_state = cx.new(|cx| NotebookState::new(state.clone(), cx));
        Self::register_studio_panels(&state, &notebook_state, cx);

        let (dock_area, dock_skin) =
            DockSkin::dock_area("colab-studio-dock", Some(DOCK_LAYOUT_VERSION), window, cx);

        let saved_layout = state.read(cx).settings.dock_layout.clone();
        let restored = saved_layout
            .and_then(|val| serde_json::from_value::<DockAreaState>(val).ok())
            .filter(|layout| layout.version == Some(DOCK_LAYOUT_VERSION))
            .is_some_and(|layout| {
                dock_area
                    .update(cx, |area, cx| area.load(layout, window, cx))
                    .is_ok()
            });

        if !restored {
            Self::install_default_layout(&state, &notebook_state, &dock_area, window, cx);
        }

        let state_for_persist = state.clone();
        let dock_sub = cx.subscribe(&dock_area, move |_, dock, event: &DockEvent, cx| {
            if matches!(event, DockEvent::LayoutChanged) {
                let dumped = dock.read(cx).dump(cx);
                match serde_json::to_value(&dumped) {
                    Ok(json_val) => {
                        state_for_persist.update(cx, |s, _| s.save_dock_layout(json_val));
                    }
                    Err(err) => {
                        warn!(%err, "Failed to serialize dock layout snapshot");
                    }
                }
            }
        });

        let state_sub = cx.observe(&state, |_, _, cx| cx.notify());

        // Close protection: intercept window close when active Colab VMs exist.
        let allow_direct_close = Rc::new(Cell::new(false));
        let state_for_close = state.clone();
        let allow_for_close = Rc::clone(&allow_direct_close);
        window.on_window_should_close(cx, move |window, cx| {
            if allow_for_close.get() || state_for_close.read(cx).sessions.is_empty() {
                state_for_close.update(cx, |s, _| s.shutdown_background_services());
                return true;
            }
            open_close_guard_dialog(
                state_for_close.clone(),
                Rc::clone(&allow_for_close),
                window,
                cx,
            );
            false
        });

        let state_for_quit = state.clone();
        let quit_sub = cx.on_app_quit(move |_, cx| {
            state_for_quit.update(cx, |s, _| s.shutdown_background_services());
            async {}
        });

        // Poll native Windows System Tray menu events on the window task loop.
        let state_for_tray = state.clone();
        let allow_for_tray = Rc::clone(&allow_direct_close);
        let window_handle = window.window_handle();
        cx.spawn(async move |_this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let events = cx.update(|cx| state_for_tray.read(cx).drain_tray_events());
                for ev in events {
                    let state_ref = state_for_tray.clone();
                    let allow_ref = Rc::clone(&allow_for_tray);
                    let res = window_handle.update(cx, |_, window, cx| match ev {
                        TrayEvent::Restore => {
                            window.activate_window();
                        }
                        TrayEvent::StopAll => {
                            state_ref.update(cx, |s, cx| s.stop_all_sessions(None, cx));
                        }
                        TrayEvent::Quit => {
                            if state_ref.read(cx).sessions.is_empty() {
                                allow_ref.set(true);
                                cx.quit();
                            } else {
                                window.activate_window();
                                open_close_guard_dialog(state_ref, allow_ref, window, cx);
                            }
                        }
                    });
                    if res.is_err() {
                        return;
                    }
                }
            }
        })
        .detach();

        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            page: Page::Home,
            page_revision: 0,
            focus,
            collapsed: false,
            logo: std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../../../../assets/brand/colab-dashboard.png").to_vec(),
            )),
            landscapes: [horizon::landscape(false), horizon::landscape(true)],
            state,
            notebook_state,
            dock_area,
            _dock_skin: dock_skin,
            _subscriptions: vec![dock_sub, state_sub, quit_sub],
        }
    }

    fn register_studio_panels(
        state: &Entity<AppState>,
        notebook_state: &Entity<NotebookState>,
        cx: &mut App,
    ) {
        let s_acct = state.clone();
        register_panel(cx, ACCOUNTS_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| AccountsPanel::new(s_acct.clone(), cx)))
        });

        let s_sess = state.clone();
        register_panel(cx, SESSIONS_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| SessionsPanel::new(s_sess.clone(), cx)))
        });

        let s_tel = state.clone();
        register_panel(cx, TELEMETRY_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| TelemetryPanel::new(s_tel.clone(), cx)))
        });

        let s_nb = state.clone();
        let nb_state = notebook_state.clone();
        register_panel(cx, NOTEBOOK_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| NotebookPanel::new(s_nb.clone(), nb_state.clone(), cx)))
        });

        let s_insp = state.clone();
        register_panel(cx, INSPECTOR_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| InspectorPanel::new(s_insp.clone(), cx)))
        });

        let s_act = state.clone();
        register_panel(cx, ACTIVITY_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| ActivityPanel::new(s_act.clone(), cx)))
        });

        let s_files = state.clone();
        register_panel(cx, FILES_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| FilesPanel::new(s_files.clone(), cx)))
        });

        let s_term = state.clone();
        register_panel(cx, TERMINAL_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| TerminalPanel::new(s_term.clone(), cx)))
        });

        let s_pkgs = state.clone();
        register_panel(cx, PACKAGES_PANEL_NAME, move |_, _, cx| {
            panel_handle(cx.new(|cx| PackagesPanel::new(s_pkgs.clone(), cx)))
        });
    }

    fn install_default_layout(
        state: &Entity<AppState>,
        notebook_state: &Entity<NotebookState>,
        dock_area: &Entity<DockArea>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let accounts = panel_handle(cx.new(|cx| AccountsPanel::new(state.clone(), cx)));
        let notebook = panel_handle(
            cx.new(|cx| NotebookPanel::new(state.clone(), notebook_state.clone(), cx)),
        );
        let sessions = panel_handle(cx.new(|cx| SessionsPanel::new(state.clone(), cx)));
        let telemetry = panel_handle(cx.new(|cx| TelemetryPanel::new(state.clone(), cx)));
        let files = panel_handle(cx.new(|cx| FilesPanel::new(state.clone(), cx)));
        let packages = panel_handle(cx.new(|cx| PackagesPanel::new(state.clone(), cx)));
        let inspector = panel_handle(cx.new(|cx| InspectorPanel::new(state.clone(), cx)));
        let activity = panel_handle(cx.new(|cx| ActivityPanel::new(state.clone(), cx)));
        let terminal = panel_handle(cx.new(|cx| TerminalPanel::new(state.clone(), cx)));

        dock_area.update(cx, |area, cx| {
            area.set_center(
                DockLayout::tabs()
                    .panel_view(notebook, cx)
                    .panel_view(sessions, cx)
                    .panel_view(files, cx)
                    .panel_view(packages, cx)
                    .panel_view(telemetry, cx),
                window,
                cx,
            );
            area.set_dock(
                DockPlacement::Left,
                DockLayout::tabs().panel_view(accounts, cx),
                window,
                cx,
            );
            area.set_dock_size(DockPlacement::Left, px(290.0), window, cx);
            area.set_dock(
                DockPlacement::Right,
                DockLayout::tabs().panel_view(inspector, cx),
                window,
                cx,
            );
            area.set_dock_size(DockPlacement::Right, px(290.0), window, cx);
            area.set_dock(
                DockPlacement::Bottom,
                DockLayout::tabs()
                    .panel_view(terminal, cx)
                    .panel_view(activity, cx),
                window,
                cx,
            );
            area.set_dock_size(DockPlacement::Bottom, px(215.0), window, cx);
        });
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.weak_entity();
        let state_reset = self.state.clone();
        let nb_reset = self.notebook_state.clone();
        let dock_reset = self.dock_area.clone();
        let on_reset: LayoutResetHandler = Rc::new(move |window, cx| {
            state_reset.update(cx, |s, _| s.clear_dock_layout());
            Self::install_default_layout(&state_reset, &nb_reset, &dock_reset, window, cx);
        });
        open_command_palette(
            self.state.clone(),
            self.notebook_state.clone(),
            self.dock_area.clone(),
            on_reset,
            Rc::new(move |studio, window, cx| {
                let _ = workspace.update(cx, |view, cx| {
                    view.navigate(
                        if studio {
                            Page::Studio
                        } else {
                            Page::Panel(NOTEBOOK_PANEL_NAME)
                        },
                        window,
                        cx,
                    );
                });
            }),
            window,
            cx,
        );
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = window.viewport_size().width;
        let compact = self.collapsed || width < px(1000.) || self.page == Page::Studio;
        let rail = self.sidebar(compact, cx);
        let top_bar = self.render_top_bar(width, cx);
        let theme = cx.theme();
        let app_read = self.state.read(cx);
        let banner = app_read.banner.clone();
        let diag_warning: Option<String> = match &app_read.snapshot.status {
            ConnectionStatus::Failed(err) => Some(
                app_read
                    .t("diagnostics.sidecar_missing")
                    .replace("{error}", err),
            ),
            ConnectionStatus::Connected => app_read
                .snapshot
                .diagnostics
                .as_ref()
                .filter(|d| !d.colab_cli_available)
                .map(|_| app_read.t("diagnostics.cli_missing").to_owned()),
            ConnectionStatus::Connecting => None,
        };
        let state_dismiss = self.state.clone();
        let state_retry = self.state.clone();
        let retry_label = app_read.t("diagnostics.retry").to_owned();

        let mut root = v_flex()
            .flex_1()
            .min_w(px(0.))
            .bg(theme.background)
            .track_focus(&self.focus)
            .on_action(cx.listener(|view, _: &OpenCommandPalette, window, cx| {
                view.open_palette(window, cx);
            }))
            .child(top_bar);

        if let Some(warn_msg) = diag_warning {
            root = root.child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .bg(theme.secondary)
                    .border_b_1()
                    .border_color(theme.warning)
                    .child(icon("triangle-alert").text_color(theme.warning))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(warn_msg),
                    )
                    .child(
                        Button::new("diag-retry-btn")
                            .primary()
                            .label(retry_label)
                            .on_click(move |_, _, cx| {
                                state_retry.update(cx, |s, cx| s.trigger_probe_and_refresh(cx));
                            }),
                    ),
            );
        }

        if let Some(notice) = banner {
            let border_color = match notice.level {
                NoticeLevel::Info => theme.info,
                NoticeLevel::Success => theme.success,
                NoticeLevel::Warning => theme.warning,
                NoticeLevel::Error => theme.danger,
            };
            root = root.child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .justify_between()
                    .items_center()
                    .bg(theme.secondary)
                    .border_b_1()
                    .border_color(border_color)
                    .gap_3()
                    .child(icon("info").text_color(border_color))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(notice.message),
                    )
                    .child(
                        Button::new("dismiss-banner")
                            .ghost()
                            .icon(icon("x"))
                            .on_click(move |_, _, cx| {
                                state_dismiss.update(cx, |s, cx| s.clear_banner(cx));
                            }),
                    )
                    .with_animation(
                        ("banner-entry", notice.created_ms as usize),
                        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                        |bar, t| bar.opacity(t).relative().top(px(-6. * (1. - t))),
                    ),
            );
        }

        let content = match self.page {
            Page::Home => self
                .overview(width - px(if compact { 68. } else { 222. }), cx)
                .into_any_element(),
            Page::Panel(name) => self
                .panel_view(name, cx)
                .map(|panel| div().size_full().p_3().child(panel).into_any_element())
                .unwrap_or_else(|| self.dock_area.clone().into_any_element()),
            Page::Studio => self.dock_area.clone().into_any_element(),
        };
        h_flex()
            .items_stretch()
            .size_full()
            .text_color(theme.foreground)
            .child(rail)
            .child(
                root.child(
                    div()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .child(content)
                        .with_animation(
                            ("page-entry", self.page_revision),
                            Animation::new(Duration::from_millis(220))
                                .with_easing(ease_out_quint()),
                            |page, t| page.opacity(t).relative().top(px(10. * (1. - t))),
                        ),
                ),
            )
    }
}
