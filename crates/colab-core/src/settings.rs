// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Persistent desktop settings and serialized dock layout storage.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::warn;

use crate::error::CoreError;

/// Persisted color theme preference for the desktop shell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    /// Dark theme palette (default).
    #[default]
    Dark,
    /// Light theme palette.
    Light,
}

/// Persisted user interface language code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguageCode {
    /// Turkish UI localization (`locales/tr.json`).
    #[default]
    Tr,
    /// English UI localization (`locales/en.json`).
    En,
}

impl LanguageCode {
    /// Returns the short uppercase toggle button label (`"TR"` or `"EN"`).
    pub const fn short_code(self) -> &'static str {
        match self {
            Self::Tr => "TR",
            Self::En => "EN",
        }
    }

    /// Toggles between Turkish and English.
    pub const fn toggled(self) -> Self {
        match self {
            Self::Tr => Self::En,
            Self::En => Self::Tr,
        }
    }
}

/// Persistent desktop configuration saved across application restarts.
///
/// Stores theme preference, active localization language, opaque serialized
/// `gpui_component::dock::DockAreaState` JSON tree, telemetry sampling cadence,
/// and cost-protection / notification preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    /// Active UI theme mode (`dark` or `light`).
    #[serde(default)]
    pub theme: ThemePreference,
    /// Active UI localization (`tr` or `en`).
    #[serde(default)]
    pub language: LanguageCode,
    /// Serialized `DockAreaState` JSON captured from `DockArea::dump`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dock_layout: Option<Value>,
    /// Hardware telemetry polling cadence in seconds (`2..=5`, default `3`).
    #[serde(default = "default_telemetry_interval_secs")]
    pub telemetry_interval_secs: u8,
    /// Whether global Idle Auto-Stop protection is enabled.
    #[serde(default = "default_true")]
    pub idle_autostop_enabled: bool,
    /// Global idle timeout in minutes before automatic VM shutdown (default `30`).
    #[serde(default = "default_idle_autostop_minutes")]
    pub idle_autostop_minutes: u32,
    /// Whether Windows Toast desktop notifications are enabled.
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    /// Minimum cell execution seconds before a completion toast is raised.
    #[serde(default = "default_long_cell_notify_secs")]
    pub long_cell_notify_secs: u64,
    /// GPU VRAM utilization percentage threshold for high-memory alerts.
    #[serde(default = "default_vram_alert_threshold_pct")]
    pub vram_alert_threshold_pct: u8,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::default(),
            language: LanguageCode::default(),
            dock_layout: None,
            telemetry_interval_secs: default_telemetry_interval_secs(),
            idle_autostop_enabled: default_true(),
            idle_autostop_minutes: default_idle_autostop_minutes(),
            notifications_enabled: default_true(),
            long_cell_notify_secs: default_long_cell_notify_secs(),
            vram_alert_threshold_pct: default_vram_alert_threshold_pct(),
        }
    }
}

const fn default_telemetry_interval_secs() -> u8 {
    3
}

const fn default_true() -> bool {
    true
}

const fn default_idle_autostop_minutes() -> u32 {
    30
}

const fn default_long_cell_notify_secs() -> u64 {
    15
}

const fn default_vram_alert_threshold_pct() -> u8 {
    95
}

/// File-backed store reading and atomically writing [`AppSettings`].
#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    /// Creates a store targeting the default OS-specific user config directory.
    ///
    /// Respects `COLAB_DASHBOARD_STATE_DIR` when set; otherwise uses
    /// `%APPDATA%/colab-dashboard/settings.json` on Windows or
    /// `~/.config/colab-dashboard/settings.json` on Unix platforms.
    pub fn default_location() -> Self {
        Self {
            path: default_state_dir().join("settings.json"),
        }
    }

    /// Creates a store targeting an explicit JSON file path (useful in tests).
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Returns the resolved file path managed by this store.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads persisted settings, returning [`AppSettings::default`] if the file
    /// does not exist or contains invalid JSON.
    pub fn load(&self) -> AppSettings {
        if !self.path.is_file() {
            return AppSettings::default();
        }
        match fs::read_to_string(&self.path) {
            Ok(content) => match serde_json::from_str::<AppSettings>(&content) {
                Ok(parsed) => parsed,
                Err(err) => {
                    warn!(path = %self.path.display(), %err, "Failed to parse settings.json; using defaults");
                    AppSettings::default()
                }
            },
            Err(err) => {
                warn!(path = %self.path.display(), %err, "Failed to read settings.json; using defaults");
                AppSettings::default()
            }
        }
    }

    /// Atomically persists `settings` to disk via a sibling temporary file.
    pub fn save(&self, settings: &AppSettings) -> Result<(), CoreError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let encoded =
            serde_json::to_string_pretty(settings).map_err(colab_protocol::ProtocolError::from)?;
        let tmp_path = self.path.with_extension("json.tmp");
        fs::write(&tmp_path, encoded)?;
        fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}

fn default_state_dir() -> PathBuf {
    if let Ok(override_dir) = env::var("COLAB_DASHBOARD_STATE_DIR")
        && !override_dir.trim().is_empty()
    {
        return PathBuf::from(override_dir);
    }

    #[cfg(windows)]
    if let Some(appdata) = env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("colab-dashboard");
    }

    if let Some(home) = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")) {
        return PathBuf::from(home).join(".config").join("colab-dashboard");
    }

    PathBuf::from(".colab-dashboard")
}

#[cfg(test)]
mod tests {
    use super::{AppSettings, LanguageCode, SettingsStore, ThemePreference};
    use serde_json::json;

    #[test]
    fn settings_roundtrip_and_fallback_on_missing_file() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!(
            "colab-dashboard-settings-test-{}",
            std::process::id()
        ));
        let path = dir.join("settings.json");
        let _ = std::fs::remove_dir_all(&dir);

        let store = SettingsStore::at_path(&path);
        assert_eq!(store.load(), AppSettings::default());

        let custom = AppSettings {
            theme: ThemePreference::Light,
            language: LanguageCode::En,
            dock_layout: Some(json!({ "version": 1, "center": {} })),
            telemetry_interval_secs: 2,
            idle_autostop_enabled: true,
            idle_autostop_minutes: 15,
            notifications_enabled: false,
            long_cell_notify_secs: 20,
            vram_alert_threshold_pct: 90,
        };
        store.save(&custom)?;
        assert_eq!(store.load(), custom);
        assert_eq!(LanguageCode::Tr.toggled(), LanguageCode::En);

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
