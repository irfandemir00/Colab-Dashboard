// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Dock panel for Python package management (`uv pip install --system` with
//! `pip` fallback and `requirements.txt` upload), live installation log
//! streaming, one-click Google Drive mounting (`/content/drive`), and direct
//! "Open in Colab Web UI" browser handoff.

use std::sync::Arc;
use std::time::Duration;

use colab_protocol::{
    DriveMountParams, DriveMountResult, DriveMountStatus, InstalledPackage, PackageInstallerKind,
    PackagesInstallParams, PackagesListParams, SessionRuntimeStatus, SidecarEvent,
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, PathPromptOptions, Render, StatefulInteractiveElement, Styled,
    Subscription, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};

use crate::app_state::{AppState, NoticeLevel};
use crate::bridge::{
    acquire_client, call_drive_mount, call_packages_install, call_packages_list,
    open_url_in_browser,
};

/// Stable panel registry identifier for [`PackagesPanel`].
pub const PACKAGES_PANEL_NAME: &str = "PackagesPanel";

/// Maximum live install log lines retained in memory per session.
const MAX_INSTALL_LOG_LINES: usize = 400;

/// Dockable panel managing remote Python packages, Google Drive mount, and Web UI link.
pub struct PackagesPanel {
    app_state: Entity<AppState>,
    focus_handle: FocusHandle,
    bound_session_key: Option<(String, String)>,
    installer: PackageInstallerKind,
    packages: Vec<InstalledPackage>,
    loading_packages: bool,
    installing: bool,
    active_stream_id: Option<String>,
    install_logs: Vec<(String, bool)>,
    mounting_drive: bool,
    drive_result: Option<DriveMountResult>,
    status_error: Option<String>,
    filter_input: Option<Entity<InputState>>,
    install_input: Option<Entity<InputState>>,
    _input_subs: Vec<Subscription>,
    _app_sub: Subscription,
}

impl PackagesPanel {
    /// Creates a new [`PackagesPanel`] observing [`AppState`] and subscribing
    /// to live `package_log` streaming events.
    pub fn new(app_state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let app_sub = cx.observe(&app_state, |this, _, cx| {
            this.sync_session_binding(cx);
            cx.notify();
        });
        let panel = Self {
            app_state,
            focus_handle: cx.focus_handle(),
            bound_session_key: None,
            installer: PackageInstallerKind::Uv,
            packages: Vec::new(),
            loading_packages: false,
            installing: false,
            active_stream_id: None,
            install_logs: Vec::new(),
            mounting_drive: false,
            drive_result: None,
            status_error: None,
            filter_input: None,
            install_input: None,
            _input_subs: Vec::new(),
            _app_sub: app_sub,
        };
        panel.start_package_log_pump(cx);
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
            self.bound_session_key = next;
            self.packages.clear();
            self.install_logs.clear();
            self.drive_result = None;
            self.status_error = None;
            cx.notify();
        }
    }

    fn start_package_log_pump(&self, cx: &mut Context<Self>) {
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.spawn(async move |this, cx| {
            let mut receiver = None;
            loop {
                if receiver.is_none() {
                    let s = Arc::clone(&shared);
                    let acquired = cx
                        .background_executor()
                        .spawn(async move {
                            acquire_client(&s)
                                .ok()
                                .map(|(_, client)| client.subscribe_events())
                        })
                        .await;
                    if let Some(rx) = acquired {
                        receiver = Some(rx);
                    } else {
                        cx.background_executor()
                            .timer(Duration::from_millis(800))
                            .await;
                        continue;
                    }
                }
                if let Some(rx) = receiver.as_mut() {
                    let mut batch = Vec::new();
                    while let Ok(ev) = rx.try_recv() {
                        if let SidecarEvent::PackageLog(log_ev) = ev {
                            batch.push(log_ev);
                        }
                    }
                    if !batch.is_empty() {
                        let ok = this.update(cx, |panel, cx| {
                            let active = panel.active_stream_id.as_deref();
                            for item in batch {
                                if active.is_none() || active == Some(item.stream_id.as_str()) {
                                    if panel.install_logs.len() >= MAX_INSTALL_LOG_LINES {
                                        panel.install_logs.remove(0);
                                    }
                                    panel.install_logs.push((item.line, item.is_stderr));
                                }
                            }
                            cx.notify();
                        });
                        if ok.is_err() {
                            return;
                        }
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
    }

    fn refresh_packages(&mut self, cx: &mut Context<Self>) {
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        self.loading_packages = true;
        self.status_error = None;
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_packages_list(
                        &shared,
                        PackagesListParams {
                            account_id,
                            session,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.loading_packages = false;
                match res {
                    Ok(listed) => {
                        panel.installer = listed.installer;
                        panel.packages = listed.packages;
                        panel.status_error = None;
                    }
                    Err(err) => {
                        panel.status_error = Some(err.message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_packages(
        &mut self,
        packages: Vec<String>,
        requirements_text: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.installing {
            return;
        }
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        let stream_id = format!(
            "pkg-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis())
        );
        self.installing = true;
        self.active_stream_id = Some(stream_id.clone());
        self.install_logs.clear();
        self.status_error = None;
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_packages_install(
                        &shared,
                        PackagesInstallParams {
                            account_id,
                            session,
                            packages,
                            requirements_text,
                            stream_id,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.installing = false;
                match res {
                    Ok(outcome) => {
                        panel.installer = outcome.installer;
                        let level = if outcome.success {
                            NoticeLevel::Success
                        } else {
                            NoticeLevel::Error
                        };
                        panel.app_state.update(cx, |app, cx| {
                            app.push_activity(level, outcome.summary.clone());
                            cx.notify();
                        });
                        if outcome.success {
                            panel.refresh_packages(cx);
                        } else {
                            panel.status_error = Some(outcome.summary);
                        }
                    }
                    Err(err) => {
                        panel.status_error = Some(err.message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_requirements_file(&mut self, cx: &mut Context<Self>) {
        let panel = cx.entity().clone();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select requirements.txt to install on Colab VM".into()),
        });
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                panel.update(cx, |p, cx| {
                    p.install_packages(Vec::new(), Some(text), cx);
                });
            }
        })
        .detach();
    }

    fn mount_drive(&mut self, cx: &mut Context<Self>) {
        if self.mounting_drive {
            return;
        }
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        self.mounting_drive = true;
        self.status_error = None;
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_drive_mount(
                        &shared,
                        DriveMountParams {
                            account_id,
                            session,
                            mount_point: "/content/drive".to_owned(),
                            force_remount: false,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.mounting_drive = false;
                match res {
                    Ok(mount) => {
                        let lvl = match mount.status {
                            DriveMountStatus::Mounted | DriveMountStatus::AlreadyMounted => {
                                NoticeLevel::Success
                            }
                            DriveMountStatus::AuthRequired => NoticeLevel::Warning,
                            DriveMountStatus::Failed => NoticeLevel::Error,
                        };
                        panel.app_state.update(cx, |app, cx| {
                            app.push_activity(lvl, mount.message.clone());
                            cx.notify();
                        });
                        panel.drive_result = Some(mount);
                    }
                    Err(err) => {
                        panel.status_error = Some(err.message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_input.is_some() {
            return;
        }
        let (filter_ph, install_ph) = {
            let app = self.app_state.read(cx);
            (
                app.t("packages.filter_placeholder").to_owned(),
                app.t("packages.install_placeholder").to_owned(),
            )
        };
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(filter_ph));
        let install = cx.new(|cx| InputState::new(window, cx).placeholder(install_ph));
        let sub_f = cx.subscribe(&filter, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_i = cx.subscribe(&install, |this, state, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let specs: Vec<String> = state
                    .read(cx)
                    .value()
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect();
                if !specs.is_empty() {
                    this.install_packages(specs, None, cx);
                }
            }
        });
        self.filter_input = Some(filter);
        self.install_input = Some(install);
        self._input_subs = vec![sub_f, sub_i];
    }
}

impl EventEmitter<PanelEvent> for PackagesPanel {}

impl Focusable for PackagesPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for PackagesPanel {
    fn panel_name(&self) -> &'static str {
        PACKAGES_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for PackagesPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.app_state.read(cx).t("panel.packages").to_owned()
    }
}

impl Render for PackagesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        let theme = cx.theme();
        let app = self.app_state.read(cx);

        let no_session_title = app.t("packages.no_session_title").to_owned();
        let no_session_desc = app.t("packages.no_session_desc").to_owned();
        let refresh_lbl = app.t("toolbar.refresh").to_owned();
        let install_lbl = app.t("packages.install").to_owned();
        let req_lbl = app.t("packages.install_req").to_owned();
        let mount_drive_lbl = app.t("packages.mount_drive").to_owned();
        let open_web_lbl = app.t("packages.open_web").to_owned();
        let auth_drive_lbl = app.t("packages.authorize_drive").to_owned();
        let logs_title = app.t("packages.logs_title").to_owned();
        let empty_pkgs_lbl = app.t("packages.empty_list").to_owned();

        let Some((acct_id, sess_name)) = self.bound_session_key.clone() else {
            return crate::views::style::runtime_prompt(
                &self.app_state,
                "package",
                no_session_title,
                no_session_desc,
                cx,
            );
        };

        let app_for_web = self.app_state.clone();
        let top_actions = h_flex()
            .flex_wrap()
            .gap_2()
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
                        div()
                            .px_2()
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(theme.primary)
                            .text_xs()
                            .text_color(theme.primary_foreground)
                            .child(format!("Backend: {}", self.installer.display_label())),
                    )
                    .child(
                        Button::new("pkg-refresh-btn")
                            .label(refresh_lbl)
                            .disabled(self.loading_packages)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_packages(cx))),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("pkg-mount-drive")
                            .icon(crate::views::style::icon("hard-drive"))
                            .label(mount_drive_lbl)
                            .disabled(self.mounting_drive)
                            .on_click(cx.listener(|this, _, _, cx| this.mount_drive(cx))),
                    )
                    .child(
                        Button::new("pkg-open-web")
                            .primary()
                            .icon(crate::views::style::icon("external-link"))
                            .label(open_web_lbl)
                            .on_click(move |_, _, cx| {
                                app_for_web.update(cx, |s, cx| {
                                    s.open_session_in_browser(
                                        acct_id.clone(),
                                        sess_name.clone(),
                                        cx,
                                    );
                                });
                            }),
                    ),
            );

        let mut root = v_flex().size_full().bg(theme.background).child(top_actions);

        if let Some(drive) = &self.drive_result {
            let color = match drive.status {
                DriveMountStatus::Mounted | DriveMountStatus::AlreadyMounted => theme.success,
                DriveMountStatus::AuthRequired => theme.warning,
                DriveMountStatus::Failed => theme.danger,
            };
            let mut drive_bar = h_flex()
                .w_full()
                .px_3()
                .py_2()
                .justify_between()
                .items_center()
                .gap_2()
                .bg(theme.secondary)
                .border_b_1()
                .border_color(color)
                .child(
                    div()
                        .text_xs()
                        .text_color(color)
                        .child(drive.message.clone()),
                );

            if let Some(url) = &drive.auth_url {
                let target_url = url.clone();
                drive_bar = drive_bar.child(
                    Button::new("drive-auth-open")
                        .primary()
                        .label(auth_drive_lbl)
                        .on_click(move |_, _, _| {
                            let _ = open_url_in_browser(&target_url);
                        }),
                );
            }
            root = root.child(drive_bar);
        }

        if let Some(err) = &self.status_error {
            root = root.child(
                div()
                    .w_full()
                    .px_3()
                    .py_1()
                    .bg(theme.secondary)
                    .border_b_1()
                    .border_color(theme.danger)
                    .text_xs()
                    .text_color(theme.danger)
                    .child(err.clone()),
            );
        }

        // Install bar
        let mut install_bar = h_flex().w_full().p_3().gap_2().items_center();
        if let Some(input) = &self.install_input {
            let input_ref = input.clone();
            install_bar = install_bar
                .child(div().flex_1().child(Input::new(input)))
                .child(
                    Button::new("pkg-install-btn")
                        .primary()
                        .label(install_lbl)
                        .disabled(self.installing)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let specs: Vec<String> = input_ref
                                .read(cx)
                                .value()
                                .split_whitespace()
                                .map(str::to_owned)
                                .collect();
                            if !specs.is_empty() {
                                this.install_packages(specs, None, cx);
                            }
                        })),
                )
                .child(
                    Button::new("pkg-req-btn")
                        .label(req_lbl)
                        .disabled(self.installing)
                        .on_click(cx.listener(|this, _, _, cx| this.pick_requirements_file(cx))),
                );
        }
        root = root.child(install_bar);

        // Split: Left installed packages + filter, Right live install log console
        let query = self
            .filter_input
            .as_ref()
            .map(|i| i.read(cx).value().to_lowercase())
            .unwrap_or_default();
        let filtered: Vec<&InstalledPackage> = self
            .packages
            .iter()
            .filter(|p| {
                query.is_empty()
                    || p.name.to_lowercase().contains(&query)
                    || p.version.to_lowercase().contains(&query)
            })
            .collect();

        let mut pkg_col = v_flex()
            .flex_1()
            .h_full()
            .p_3()
            .gap_2()
            .border_r_1()
            .border_color(theme.border);
        if let Some(filter) = &self.filter_input {
            pkg_col = pkg_col.child(Input::new(filter));
        }

        if filtered.is_empty() {
            pkg_col = pkg_col.child(
                div()
                    .p_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(empty_pkgs_lbl),
            );
        } else {
            let mut rows = v_flex().w_full().gap_1();
            for pkg in filtered {
                rows = rows.child(
                    h_flex()
                        .w_full()
                        .px_2()
                        .py_1()
                        .justify_between()
                        .rounded(px(4.0))
                        .bg(theme.secondary)
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(pkg.name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(pkg.version.clone()),
                        ),
                );
            }
            pkg_col = pkg_col.child(
                rows.flex_1()
                    .min_h(px(0.))
                    .id("packages-list")
                    .overflow_y_scroll(),
            );
        }

        let mut logs_col = v_flex()
            .w(gpui::relative(0.48))
            .h_full()
            .p_3()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(logs_title),
            );
        let mut log_box = v_flex()
            .flex_1()
            .w_full()
            .p_2()
            .gap(px(2.0))
            .rounded(px(6.0))
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border);
        for (line, is_err) in self.install_logs.iter().rev().take(60).rev() {
            log_box = log_box.child(
                div()
                    .text_xs()
                    .text_color(if *is_err {
                        theme.danger
                    } else {
                        theme.foreground
                    })
                    .child(line.clone()),
            );
        }
        logs_col = logs_col.child(log_box.min_h(px(0.)).id("install-log").overflow_y_scroll());

        root.child(
            h_flex()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .child(pkg_col)
                .child(logs_col),
        )
    }
}
