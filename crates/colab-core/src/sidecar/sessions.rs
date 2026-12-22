// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Typed Colab runtime session RPCs on [`SidecarClient`].
//! Covers listing, allocating, stopping, restarting, and web-URL lookup for
//! remote VM assignments across one or all account profiles.

use colab_protocol::{
    BridgeMethod, CreateSessionParams, CreateSessionResult, ListSessionsParams, ListSessionsResult,
    RestartKernelParams, RestartKernelResult, StopAllSessionsParams, StopAllSessionsResult,
    StopSessionParams, StopSessionResult, WebUrlParams, WebUrlResult,
};

use super::{REMOTE_ALLOCATION_TIMEOUT, STANDARD_RPC_TIMEOUT, SidecarClient};
use crate::error::CoreError;

impl SidecarClient {
    /// Lists active Colab runtime assignments across one or all accounts.
    pub async fn list_sessions(
        &self,
        account_id: Option<String>,
    ) -> Result<ListSessionsResult, CoreError> {
        let params = ListSessionsParams { account_id };
        self.call_typed(
            BridgeMethod::SessionsList.as_str(),
            Some(&params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Allocates a new CPU, GPU, or TPU runtime on the specified account.
    pub async fn create_session(
        &self,
        params: &CreateSessionParams,
    ) -> Result<CreateSessionResult, CoreError> {
        self.call_typed(
            BridgeMethod::SessionsCreate.as_str(),
            Some(params),
            REMOTE_ALLOCATION_TIMEOUT,
        )
        .await
    }

    /// Stops and unassigns a single Colab runtime session.
    pub async fn stop_session(
        &self,
        account_id: String,
        session: String,
    ) -> Result<StopSessionResult, CoreError> {
        let params = StopSessionParams {
            account_id,
            session,
        };
        self.call_typed(
            BridgeMethod::SessionsStop.as_str(),
            Some(&params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Stops and unassigns all active Colab runtime sessions for one or all accounts.
    pub async fn stop_all_sessions(
        &self,
        account_id: Option<String>,
    ) -> Result<StopAllSessionsResult, CoreError> {
        let params = StopAllSessionsParams { account_id };
        self.call_typed(
            BridgeMethod::SessionsStopAll.as_str(),
            Some(&params),
            REMOTE_ALLOCATION_TIMEOUT,
        )
        .await
    }

    /// Restarts the Jupyter kernel inside an existing Colab runtime session.
    pub async fn restart_kernel(
        &self,
        account_id: String,
        session: String,
    ) -> Result<RestartKernelResult, CoreError> {
        let params = RestartKernelParams {
            account_id,
            session,
        };
        self.call_typed(
            BridgeMethod::SessionsRestartKernel.as_str(),
            Some(&params),
            REMOTE_ALLOCATION_TIMEOUT,
        )
        .await
    }

    /// Returns a direct Google Colab Web UI reconnect URL for an active session.
    pub async fn session_web_url(
        &self,
        account_id: String,
        session: String,
    ) -> Result<WebUrlResult, CoreError> {
        let params = WebUrlParams {
            account_id,
            session,
        };
        self.call_typed(
            BridgeMethod::SessionsWebUrl.as_str(),
            Some(&params),
            self.default_timeout,
        )
        .await
    }
}
