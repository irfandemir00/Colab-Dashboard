// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Center dock panel for browsing the remote `/content` filesystem on an active
//! Colab VM, uploading/downloading files (including drag-and-drop), creating
//! folders, deleting entries with confirmation, and editing remote UTF-8 text
//! files inline with syntax highlighting and `Ctrl+S` save support.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use colab_protocol::{
    FileTransferProgressEvent, FilesDeleteParams, FilesDownloadParams, FilesListParams,
    FilesMkdirParams, FilesReadTextParams, FilesUploadParams, FilesWriteTextParams,
    RemoteFileEntry, SidecarEvent,
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyBinding, Subscription, Window, actions,
};
use gpui_component::dock::{BasePanel, Panel, PanelEvent};
use gpui_component::input::{EditorState, InputEvent};

use crate::app_state::{AppState, NoticeLevel};
use crate::bridge::{
    acquire_client, call_files_delete, call_files_download, call_files_list, call_files_mkdir,
    call_files_read_text, call_files_upload, call_files_write_text,
};

mod dialogs;
mod render;

use render::format_bytes;

/// Stable panel registry identifier for [`FilesPanel`].
pub const FILES_PANEL_NAME: &str = "FilesPanel";

actions!(colab_files, [SaveRemoteFile]);

/// Registers `Ctrl+S` / `Cmd+S` inside the remote file editor panel.
pub fn register_files_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-s", SaveRemoteFile, Some("FilesPanel")),
        KeyBinding::new("cmd-s", SaveRemoteFile, Some("FilesPanel")),
    ]);
}

struct OpenRemoteFile {
    remote_path: String,
    name: String,
    content: String,
    dirty: bool,
    saving: bool,
    editor: Option<Entity<EditorState>>,
    _sub: Option<Subscription>,
}

/// Dockable center panel combining a `/content` file explorer and remote code editor.
pub struct FilesPanel {
    pub(super) app_state: Entity<AppState>,
    focus_handle: FocusHandle,
    bound_session_key: Option<(String, String)>,
    current_path: String,
    entries: Vec<RemoteFileEntry>,
    loading: bool,
    transferring: bool,
    transfer_progress: Option<FileTransferProgressEvent>,
    status_error: Option<String>,
    open_files: Vec<OpenRemoteFile>,
    active_file_idx: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

impl FilesPanel {
    /// Creates a new [`FilesPanel`] observing [`AppState`] and subscribing to
    /// sidecar file transfer progress notifications.
    pub fn new(app_state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&app_state, |this, _, cx| {
            this.sync_session_binding(cx);
            cx.notify();
        });
        let mut panel = Self {
            app_state,
            focus_handle: cx.focus_handle(),
            bound_session_key: None,
            current_path: "/content".to_owned(),
            entries: Vec::new(),
            loading: false,
            transferring: false,
            transfer_progress: None,
            status_error: None,
            open_files: Vec::new(),
            active_file_idx: None,
            _subscriptions: vec![sub],
        };
        panel.start_progress_pump(cx);
        panel.sync_session_binding(cx);
        panel
    }

    fn active_target(&self, cx: &App) -> Option<(String, String)> {
        let app = self.app_state.read(cx);
        let sess = app.selected_session()?;
        let target = if sess.status == colab_protocol::SessionRuntimeStatus::Orphaned {
            sess.endpoint.clone()
        } else {
            sess.name.clone()
        };
        Some((sess.account_id.clone(), target))
    }

    fn sync_session_binding(&mut self, cx: &mut Context<Self>) {
        let next = self.active_target(cx);
        if next != self.bound_session_key {
            self.bound_session_key = next.clone();
            self.current_path = "/content".to_owned();
            self.entries.clear();
            self.status_error = None;
            if next.is_some() {
                self.refresh_dir(cx);
            }
        }
    }

    fn start_progress_pump(&self, cx: &mut Context<Self>) {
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
                    let mut latest = None;
                    while let Ok(ev) = rx.try_recv() {
                        if let SidecarEvent::FileTransferProgress(progress) = ev {
                            latest = Some(progress);
                        }
                    }
                    if let Some(prog) = latest {
                        let ok = this.update(cx, |panel, cx| {
                            if prog.finished {
                                panel.transfer_progress = None;
                            } else {
                                panel.transfer_progress = Some(prog);
                            }
                            cx.notify();
                        });
                        if ok.is_err() {
                            return;
                        }
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
            }
        })
        .detach();
    }

    /// Refreshes the directory listing for `self.current_path`.
    pub fn refresh_dir(&mut self, cx: &mut Context<Self>) {
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        let path = self.current_path.clone();
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        self.loading = true;
        self.status_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_files_list(
                        &shared,
                        FilesListParams {
                            account_id,
                            session,
                            path,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.loading = false;
                match res {
                    Ok(listed) => {
                        panel.current_path = listed.path;
                        panel.entries = listed.entries;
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

    fn navigate_to(&mut self, path: String, cx: &mut Context<Self>) {
        self.current_path = path;
        self.refresh_dir(cx);
    }

    fn navigate_up(&mut self, cx: &mut Context<Self>) {
        let trimmed = self.current_path.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "/" || trimmed == "/content" {
            self.navigate_to("/content".to_owned(), cx);
            return;
        }
        let parent = match trimmed.rsplit_once('/') {
            Some(("", _)) | None => "/content".to_owned(),
            Some((dir, _)) => dir.to_owned(),
        };
        self.navigate_to(parent, cx);
    }

    /// Uploads one or more local files or directories into `self.current_path`.
    pub fn upload_local_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        let target_dir = self.current_path.clone();
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        self.transferring = true;
        self.status_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let mut total_files = 0_u32;
                    let mut total_bytes = 0_u64;
                    for local in paths {
                        let name = local
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "upload".to_owned());
                        let remote_target = if local.is_dir() {
                            target_dir.clone()
                        } else {
                            format!("{}/{}", target_dir.trim_end_matches('/'), name)
                        };
                        let res = call_files_upload(
                            &shared,
                            FilesUploadParams {
                                account_id: account_id.clone(),
                                session: session.clone(),
                                local_path: local.to_string_lossy().to_string(),
                                remote_path: remote_target,
                                transfer_id: None,
                            },
                        )?;
                        total_files = total_files.saturating_add(res.files_uploaded);
                        total_bytes = total_bytes.saturating_add(res.bytes_transferred);
                    }
                    Ok::<(u32, u64), crate::bridge::BridgeCallError>((total_files, total_bytes))
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.transferring = false;
                panel.transfer_progress = None;
                match outcome {
                    Ok((files, bytes)) => {
                        panel.app_state.update(cx, |app, cx| {
                            app.push_activity(
                                NoticeLevel::Success,
                                format!("Uploaded {files} file(s) ({})", format_bytes(bytes)),
                            );
                            cx.notify();
                        });
                        panel.refresh_dir(cx);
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

    /// Downloads a remote file to `local_path`.
    pub fn download_remote_file(
        &mut self,
        remote_path: String,
        local_path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        self.transferring = true;
        self.status_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_files_download(
                        &shared,
                        FilesDownloadParams {
                            account_id,
                            session,
                            remote_path,
                            local_path: local_path.to_string_lossy().to_string(),
                            transfer_id: None,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.transferring = false;
                panel.transfer_progress = None;
                match res {
                    Ok(done) => {
                        panel.app_state.update(cx, |app, cx| {
                            app.push_activity(
                                NoticeLevel::Success,
                                format!(
                                    "Downloaded {} ({})",
                                    done.local_path,
                                    format_bytes(done.bytes_transferred)
                                ),
                            );
                            cx.notify();
                        });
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

    /// Creates a new subdirectory inside `self.current_path`.
    pub fn create_folder(&mut self, folder_name: String, cx: &mut Context<Self>) {
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        let remote_path = format!(
            "{}/{}",
            self.current_path.trim_end_matches('/'),
            folder_name.trim_matches('/')
        );
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_files_mkdir(
                        &shared,
                        FilesMkdirParams {
                            account_id,
                            session,
                            remote_path,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                match res {
                    Ok(_) => panel.refresh_dir(cx),
                    Err(err) => panel.status_error = Some(err.message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Deletes a remote file or folder after user confirmation.
    pub fn delete_remote_path(&mut self, remote_path: String, cx: &mut Context<Self>) {
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_files_delete(
                        &shared,
                        FilesDeleteParams {
                            account_id,
                            session,
                            remote_path,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                match res {
                    Ok(deleted) => {
                        panel
                            .open_files
                            .retain(|f| f.remote_path != deleted.remote_path);
                        if panel
                            .active_file_idx
                            .is_some_and(|i| i >= panel.open_files.len())
                        {
                            panel.active_file_idx = panel.open_files.len().checked_sub(1);
                        }
                        panel.refresh_dir(cx);
                    }
                    Err(err) => panel.status_error = Some(err.message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_remote_text_file(&mut self, entry: RemoteFileEntry, cx: &mut Context<Self>) {
        if let Some(existing_idx) = self
            .open_files
            .iter()
            .position(|f| f.remote_path == entry.path)
        {
            self.active_file_idx = Some(existing_idx);
            cx.notify();
            return;
        }
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        let remote_path = entry.path.clone();
        let name = entry.name.clone();
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        self.loading = true;
        self.status_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_files_read_text(
                        &shared,
                        FilesReadTextParams {
                            account_id,
                            session,
                            remote_path,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                panel.loading = false;
                match res {
                    Ok(file) => {
                        panel.open_files.push(OpenRemoteFile {
                            remote_path: file.remote_path,
                            name,
                            content: file.content,
                            dirty: false,
                            saving: false,
                            editor: None,
                            _sub: None,
                        });
                        panel.active_file_idx = Some(panel.open_files.len().saturating_sub(1));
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

    fn save_active_remote_file(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.active_file_idx else {
            return;
        };
        let Some((account_id, session)) = self.active_target(cx) else {
            return;
        };
        let Some(file) = self.open_files.get_mut(idx) else {
            return;
        };
        if file.saving {
            return;
        }
        file.saving = true;
        let remote_path = file.remote_path.clone();
        let content = file.content.clone();
        let shared = Arc::clone(&self.app_state.read(cx).bridge);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    call_files_write_text(
                        &shared,
                        FilesWriteTextParams {
                            account_id,
                            session,
                            remote_path,
                            content,
                        },
                    )
                })
                .await;

            let _ = this.update(cx, |panel, cx| {
                if let Some(target) = panel.open_files.get_mut(idx) {
                    target.saving = false;
                    match res {
                        Ok(saved) => {
                            target.dirty = false;
                            panel.status_error = None;
                            panel.app_state.update(cx, |app, cx| {
                                app.push_activity(
                                    NoticeLevel::Success,
                                    format!(
                                        "Saved {} ({})",
                                        saved.remote_path,
                                        format_bytes(saved.bytes_written)
                                    ),
                                );
                                cx.notify();
                            });
                        }
                        Err(err) => {
                            panel.status_error = Some(err.message);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_active_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.active_file_idx else {
            return;
        };
        let Some(file) = self.open_files.get_mut(idx) else {
            return;
        };
        if file.editor.is_some() {
            return;
        }
        let lang = language_for_filename(&file.name);
        let initial_content = file.content.clone();
        let target_path = file.remote_path.clone();
        let editor_state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(lang)
                .line_number(true)
                .default_value(initial_content)
        });
        let sub = cx.subscribe(&editor_state, move |this, state, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let updated = state.read(cx).value().to_string();
                if let Some(entry) = this
                    .open_files
                    .iter_mut()
                    .find(|f| f.remote_path == target_path)
                {
                    entry.content = updated;
                    entry.dirty = true;
                }
                cx.notify();
            }
        });
        file.editor = Some(editor_state);
        file._sub = Some(sub);
    }

    fn close_file_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.open_files.len() {
            self.open_files.remove(idx);
            self.active_file_idx = if self.open_files.is_empty() {
                None
            } else {
                Some(idx.min(self.open_files.len() - 1))
            };
            cx.notify();
        }
    }
}

impl EventEmitter<PanelEvent> for FilesPanel {}

impl Focusable for FilesPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for FilesPanel {
    fn panel_name(&self) -> &'static str {
        FILES_PANEL_NAME
    }

    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl Panel for FilesPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.app_state.read(cx).t("panel.files").to_owned()
    }
}

fn language_for_filename(name: &str) -> &'static str {
    match name
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("py") => "python",
        Some("json") => "json",
        Some("yaml" | "yml") => "yaml",
        Some("md") => "markdown",
        Some("sh") => "bash",
        Some("toml") => "toml",
        _ => "text",
    }
}
