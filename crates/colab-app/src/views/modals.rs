// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Modal dialogs for adding isolated Google accounts (OAuth2 / ADC) and
//! launching new CPU/GPU/TPU Colab runtime sessions with quota error guidance.

pub mod add_account;
pub mod close_guard;
pub mod new_session;

pub use add_account::open_add_account_dialog;
pub use close_guard::open_close_guard_dialog;
pub use new_session::open_new_session_dialog;
