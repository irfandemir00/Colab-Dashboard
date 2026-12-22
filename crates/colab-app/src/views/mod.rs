// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! GPUI dock panels, modal workflows, and primary studio workspace views.

pub mod accounts;
pub mod activity;
pub mod files;
pub mod inspector;
pub mod modals;
pub mod notebook;
pub mod packages;
pub mod sessions;
pub mod style;
pub mod telemetry;
pub mod terminal;
pub mod workspace;

pub use workspace::WorkspaceView;
