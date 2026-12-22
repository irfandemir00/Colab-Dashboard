// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Thin desktop entrypoint for the Colab Dashboard GPUI application.

mod app_state;
mod bridge;
mod commands;
mod i18n;
mod notebook_state;
mod tray;
mod views;

use colab_core::{SettingsStore, ThemePreference};
use gpui::{AppContext, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_component::{Root, Theme, ThemeMode};
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

use crate::views::WorkspaceView;

fn init_logging() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("colab_app=info,colab_core=info,warn"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

fn main() {
    init_logging();
    info!("Starting Colab Dashboard");

    let initial_settings = SettingsStore::default_location().load();
    let initial_theme = match initial_settings.theme {
        ThemePreference::Dark => ThemeMode::Dark,
        ThemePreference::Light => ThemeMode::Light,
    };

    // The dashboard uses Lucide icons beyond the default GPUI component set.
    let app = gpui_platform::application().with_assets(gpui_kit_assets::AllAssets);
    app.run(move |cx| {
        gpui_component::init(cx);
        commands::register_keybindings(cx);
        views::notebook::register_notebook_keybindings(cx);
        views::files::register_files_keybindings(cx);
        Theme::change(initial_theme, None, cx);
        views::style::apply(cx);

        let bounds = Bounds::centered(None, size(px(1360.0), px(840.0)), cx);
        let options = WindowOptions {
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Colab Dashboard".into()),
                ..Default::default()
            }),
            window_min_size: Some(size(px(700.0), px(500.0))),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..WindowOptions::default()
        };

        let open_task = cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| WorkspaceView::new(window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        });

        cx.spawn(async move |cx| {
            if let Err(err) = open_task.await {
                error!(%err, "Failed to open primary desktop window");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
