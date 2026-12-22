// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Strongly typed multi-account profile and Compute Unit usage payloads for
//! JSON-RPC 2.0 communication with the Python sidecar.

use serde::{Deserialize, Serialize};

/// Authentication mechanism bound to a stored Google account profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthMethod {
    /// Interactive browser OAuth 2.0 flow stored in the OS keyring.
    OAuth2,
    /// Google Cloud Application Default Credentials (`gcloud` / service account).
    Adc,
}

impl AuthMethod {
    /// Returns a concise technical badge string suitable for UI pills.
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::OAuth2 => "OAuth2",
            Self::Adc => "ADC",
        }
    }
}

/// Persistent metadata describing an isolated Google Colab account profile.
///
/// Each profile maps to an isolated OS keyring entry (`colab-dashboard:<id>`)
/// and a dedicated session state file (`sessions_<id>.json`) so credentials
/// and active runtimes never collide across accounts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfile {
    /// Stable UUID string identifying this profile across keyring and disk state.
    pub id: String,
    /// User-defined display label (for example, `"Personal"` or `"Work"`).
    pub label: String,
    /// Verified Google account email address, if resolved from tokeninfo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Authentication strategy used to construct authorized HTTP sessions.
    pub auth_method: AuthMethod,
    /// Indicates whether credentials were imported from default `google-colab-cli`.
    #[serde(default)]
    pub imported_from_default_cli: bool,
    /// ISO-8601 UTC timestamp recording when the profile was created.
    pub created_at: String,
}

/// Account-level Colab Compute Unit (CCU) balance and hourly burn telemetry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountUsage {
    /// Profile identifier this usage snapshot belongs to.
    pub account_id: String,
    /// Remaining paid Compute Units reported by `/tun/m/ccu-info`.
    pub paid_compute_units_balance: f64,
    /// Current hourly Compute Unit consumption rate across active runtimes.
    pub consumption_rate_hourly: f64,
    /// Number of active runtime assignments currently billed to this account.
    pub assignments_count: u32,
}

/// Response payload returned by `accounts.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountListResult {
    /// All registered isolated account profiles ordered by creation time.
    pub accounts: Vec<AccountProfile>,
    /// Indicates whether a default `google-colab-cli` credential is detectable for import.
    pub default_cli_available: bool,
}

/// Request parameters for `accounts.import_default_cli`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportDefaultCliParams {
    /// Optional custom label assigned to the imported profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Request parameters for `accounts.start_oauth`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartOAuthParams {
    /// User-supplied display label for the new account profile.
    pub label: String,
    /// Whether the sidecar should open the authorization URL in the default browser.
    #[serde(default = "default_true")]
    pub open_browser: bool,
}

const fn default_true() -> bool {
    true
}

/// Response payload returned by `accounts.start_oauth`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartOAuthResult {
    /// Opaque server-side flow identifier required by `accounts.complete_oauth`.
    pub flow_id: String,
    /// Google OAuth 2.0 consent URL for the user to approve in a browser.
    pub auth_url: String,
    /// Whether the sidecar successfully launched the system browser automatically.
    pub browser_opened: bool,
}

/// Request parameters for `accounts.complete_oauth`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteOAuthParams {
    /// Pending OAuth flow identifier returned by `accounts.start_oauth`.
    pub flow_id: String,
    /// Authorization code copied by the user from Google's consent landing page.
    pub authorization_code: String,
}

/// Request parameters for `accounts.add_adc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddAdcParams {
    /// User-supplied display label for the ADC account profile.
    pub label: String,
}

/// Request parameters for `accounts.update_label`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAccountLabelParams {
    /// Target profile identifier.
    pub account_id: String,
    /// New non-empty display label.
    pub label: String,
}

/// Single-account selector parameters shared by remove and usage RPCs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountIdParams {
    /// Target profile identifier.
    pub account_id: String,
}

/// Response payload returned by `accounts.remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveAccountResult {
    /// Identifier of the removed profile.
    pub account_id: String,
    /// Indicates whether a stored OS keyring credential was deleted.
    pub removed_credential: bool,
}

/// Request parameters for `accounts.usage`.
///
/// When `account_id` is `None`, the sidecar queries usage across all registered
/// profiles and returns per-account errors without failing the entire batch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageQueryParams {
    /// Optional profile identifier to scope the query to a single account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
}

/// Per-account error detail captured during multi-account batch queries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountQueryError {
    /// Profile identifier whose remote request failed.
    pub account_id: String,
    /// Concise English technical diagnostic message.
    pub message: String,
}

/// Response payload returned by `accounts.usage`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageQueryResult {
    /// Successfully fetched Compute Unit usage snapshots.
    pub usages: Vec<AccountUsage>,
    /// Per-account failures that did not block other profiles from succeeding.
    #[serde(default)]
    pub errors: Vec<AccountQueryError>,
}
