// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Typed account-profile and Compute Unit usage RPCs on [`SidecarClient`].
//! Each method maps one `accounts.*` bridge method to its strongly typed
//! request/response payloads; the transport, correlation, timeout, and error
//! handling all live in the parent `sidecar` module.

use colab_protocol::{
    AccountIdParams, AccountListResult, AccountProfile, AddAdcParams, BridgeMethod,
    CompleteOAuthParams, ImportDefaultCliParams, RemoveAccountResult, StartOAuthParams,
    StartOAuthResult, UpdateAccountLabelParams, UsageQueryParams, UsageQueryResult,
};

use super::{STANDARD_RPC_TIMEOUT, SidecarClient};
use crate::error::CoreError;

impl SidecarClient {
    /// Lists all isolated Google account profiles and default CLI import status.
    pub async fn list_accounts(&self) -> Result<AccountListResult, CoreError> {
        self.call_typed::<(), AccountListResult>(
            BridgeMethod::AccountsList.as_str(),
            None,
            self.default_timeout,
        )
        .await
    }

    /// Imports the default `google-colab-cli` credential into an isolated profile.
    pub async fn import_default_cli(
        &self,
        label: Option<String>,
    ) -> Result<AccountProfile, CoreError> {
        let params = ImportDefaultCliParams { label };
        self.call_typed(
            BridgeMethod::AccountsImportDefaultCli.as_str(),
            Some(&params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Starts an interactive browser OAuth 2.0 consent flow for a new profile.
    pub async fn start_oauth(
        &self,
        label: String,
        open_browser: bool,
    ) -> Result<StartOAuthResult, CoreError> {
        let params = StartOAuthParams {
            label,
            open_browser,
        };
        self.call_typed(
            BridgeMethod::AccountsStartOAuth.as_str(),
            Some(&params),
            self.default_timeout,
        )
        .await
    }

    /// Completes a pending OAuth 2.0 flow by exchanging the copied authorization code.
    pub async fn complete_oauth(
        &self,
        flow_id: String,
        authorization_code: String,
    ) -> Result<AccountProfile, CoreError> {
        let params = CompleteOAuthParams {
            flow_id,
            authorization_code,
        };
        self.call_typed(
            BridgeMethod::AccountsCompleteOAuth.as_str(),
            Some(&params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Adds a profile backed by Google Cloud Application Default Credentials.
    pub async fn add_adc_account(&self, label: String) -> Result<AccountProfile, CoreError> {
        let params = AddAdcParams { label };
        self.call_typed(
            BridgeMethod::AccountsAddAdc.as_str(),
            Some(&params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Updates the display label of an existing account profile.
    pub async fn update_account_label(
        &self,
        account_id: String,
        label: String,
    ) -> Result<AccountProfile, CoreError> {
        let params = UpdateAccountLabelParams { account_id, label };
        self.call_typed(
            BridgeMethod::AccountsUpdateLabel.as_str(),
            Some(&params),
            self.default_timeout,
        )
        .await
    }

    /// Removes an account profile, its keyring token, and its isolated session cache.
    pub async fn remove_account(
        &self,
        account_id: String,
    ) -> Result<RemoveAccountResult, CoreError> {
        let params = AccountIdParams { account_id };
        self.call_typed(
            BridgeMethod::AccountsRemove.as_str(),
            Some(&params),
            self.default_timeout,
        )
        .await
    }

    /// Queries Compute Unit balance and hourly burn rate for one or all accounts.
    pub async fn accounts_usage(
        &self,
        account_id: Option<String>,
    ) -> Result<UsageQueryResult, CoreError> {
        let params = UsageQueryParams { account_id };
        self.call_typed(
            BridgeMethod::AccountsUsage.as_str(),
            Some(&params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }
}
