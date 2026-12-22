// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Discovery and launch configuration for the Python `colab_bridge` sidecar.

use std::env;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::CoreError;

/// Default RPC request timeout applied when a caller does not specify one.
pub const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(15);

/// Resolved execution parameters for spawning the Python sidecar process.
///
/// Decoupling launch configuration from [`crate::SidecarClient`] allows
/// seamless transition between a local `uv`/Python environment during
/// development and a bundled standalone executable in packaged releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarLaunchConfig {
    /// Executable command or path to invoke (for example, `python` or venv path).
    pub program: PathBuf,
    /// Command-line arguments passed to `program` (default: `["-m", "colab_bridge"]`).
    pub args: Vec<String>,
    /// Directory containing the `colab_bridge` Python package; added to `PYTHONPATH`.
    pub sidecar_root: PathBuf,
    /// Default timeout for RPC calls issued through this sidecar instance.
    pub default_timeout: Duration,
}

impl SidecarLaunchConfig {
    /// Constructs a launch configuration for an explicit interpreter and sidecar directory.
    pub fn for_python(program: impl Into<PathBuf>, sidecar_root: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: vec!["-m".to_owned(), "colab_bridge".to_owned()],
            sidecar_root: sidecar_root.into(),
            default_timeout: DEFAULT_RPC_TIMEOUT,
        }
    }
}

/// Discovers the `sidecar/` directory and selects the best available Python
/// interpreter automatically.
///
/// Search order for `sidecar/colab_bridge/__main__.py`:
/// 1. Explicit `COLAB_DASHBOARD_SIDECAR_DIR` environment variable, if set.
/// 2. Ancestors of the current working directory.
/// 3. Ancestors of the running binary (`std::env::current_exe()`).
///
/// Interpreter selection prefers a project-local virtual environment inside
/// `sidecar/.venv` before falling back to `COLAB_DASHBOARD_PYTHON` or system
/// `python` / `python3`.
pub fn discover_sidecar_config() -> Result<SidecarLaunchConfig, CoreError> {
    let cwd = env::current_dir()?;
    let sidecar_root = locate_sidecar_root(&cwd)?;
    let interpreter = select_python_interpreter(&sidecar_root);
    Ok(SidecarLaunchConfig::for_python(interpreter, sidecar_root))
}

/// Searches explicit env override, working directory ancestors, and executable
/// ancestors for a valid `sidecar/colab_bridge/__main__.py` layout.
fn locate_sidecar_root(cwd: &Path) -> Result<PathBuf, CoreError> {
    if let Ok(explicit) = env::var("COLAB_DASHBOARD_SIDECAR_DIR") {
        let candidate = PathBuf::from(explicit);
        if is_valid_sidecar_root(&candidate) {
            return Ok(candidate);
        }
    }

    if let Some(found) = search_ancestors_for_sidecar(cwd) {
        return Ok(found);
    }

    if let Ok(exe_path) = env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
        && let Some(found) = search_ancestors_for_sidecar(exe_dir)
    {
        return Ok(found);
    }

    Err(CoreError::SidecarNotFound {
        searched_from: cwd.to_path_buf(),
    })
}

fn search_ancestors_for_sidecar(start: &Path) -> Option<PathBuf> {
    for ancestor in start.ancestors() {
        let direct = ancestor.join("sidecar");
        if is_valid_sidecar_root(&direct) {
            return Some(direct);
        }
        if is_valid_sidecar_root(ancestor) {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn is_valid_sidecar_root(dir: &Path) -> bool {
    dir.join("colab_bridge").join("__main__.py").is_file()
}

fn select_python_interpreter(sidecar_root: &Path) -> PathBuf {
    if let Ok(explicit_python) = env::var("COLAB_DASHBOARD_PYTHON")
        && !explicit_python.trim().is_empty()
    {
        return PathBuf::from(explicit_python);
    }

    let venv_candidates = [
        sidecar_root
            .join(".venv")
            .join("Scripts")
            .join("python.exe"),
        sidecar_root.join(".venv").join("bin").join("python"),
    ];
    for candidate in venv_candidates {
        if candidate.is_file() {
            return candidate;
        }
    }

    if cfg!(windows) {
        PathBuf::from("python")
    } else {
        PathBuf::from("python3")
    }
}
