// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! [`BridgeHandle`] lifecycle, health probe, and typed RPC forwarding.
//!
//! Every simple RPC follows the same shape — clone the client handle, run the
//! typed call on the owned Tokio runtime, and map [`CoreError`] into a
//! [`BridgeCallError`] — so they are all funnelled through the private
//! `call` helper below instead of repeating that boilerplate per method.

use std::sync::Arc;
use std::time::Instant;

use colab_core::{CoreError, SidecarClient, discover_sidecar_config};
use colab_protocol::{
    AccountProfile, CreateSessionParams, CreateSessionResult, DiagnosticsResult, PingResult,
    RemoveAccountResult, RestartKernelResult, StartOAuthResult, StopAllSessionsResult,
    StopSessionResult,
};
use tokio::runtime::{Builder, Handle};
use tracing::{info, warn};

use super::{BridgeCallError, BridgeHandle, BridgeSnapshot, ConnectionStatus, FullSyncPayload};

impl BridgeHandle {
    /// Creates a lightweight Tokio runtime and spawns the discovered sidecar.
    pub fn start() -> Result<Self, String> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("colab-sidecar-rt")
            .enable_all()
            .build()
            .map_err(|err| format!("failed to initialize async runtime: {err}"))?;

        let config = discover_sidecar_config().map_err(|err| err.to_string())?;
        let client = runtime
            .block_on(async move { SidecarClient::spawn(config) })
            .map_err(|err| err.to_string())?;

        Ok(Self {
            runtime,
            client: Some(Arc::new(client)),
        })
    }

    /// Executes `bridge.ping` and `bridge.diagnostics` sequentially.
    pub fn probe(&self) -> BridgeSnapshot {
        let Some(client) = self.client.as_ref().map(Arc::clone) else {
            return BridgeSnapshot {
                status: ConnectionStatus::Failed("sidecar handle is already closed".to_owned()),
                ping: None,
                latency_ms: None,
                diagnostics: None,
            };
        };

        let result: Result<(PingResult, u128, DiagnosticsResult), CoreError> =
            self.runtime.block_on(async move {
                let started = Instant::now();
                let ping = client.ping(Some("gpui-healthcheck".to_owned())).await?;
                let latency_ms = started.elapsed().as_millis();
                let diagnostics = client.diagnostics().await?;
                Ok((ping, latency_ms, diagnostics))
            });

        match result {
            Ok((ping, latency_ms, diagnostics)) => BridgeSnapshot {
                status: ConnectionStatus::Connected,
                ping: Some(ping),
                latency_ms: Some(latency_ms),
                diagnostics: Some(diagnostics),
            },
            Err(err) => BridgeSnapshot {
                status: ConnectionStatus::Failed(err.to_string()),
                ping: None,
                latency_ms: None,
                diagnostics: None,
            },
        }
    }
    /// Runs one typed sidecar RPC on the owned Tokio runtime.
    ///
    /// Clones the live [`SidecarClient`] handle, executes the caller's future
    /// via `block_on`, and maps any [`CoreError`] into a [`BridgeCallError`]
    /// so individual RPC methods stay one-liners.
    fn call<T, Fut>(
        &self,
        rpc: impl FnOnce(Arc<SidecarClient>) -> Fut,
    ) -> Result<T, BridgeCallError>
    where
        Fut: std::future::Future<Output = Result<T, CoreError>>,
    {
        let client = self.active_client()?;
        self.runtime
            .block_on(rpc(client))
            .map_err(BridgeCallError::from_core)
    }

    /// Fetches accounts, Compute Unit usage, and active sessions in one sync pass.
    pub fn sync_all(&self) -> Result<FullSyncPayload, BridgeCallError> {
        self.call(|client| async move {
            let accounts = client.list_accounts().await?;
            let usage = client.accounts_usage(None).await?;
            let sessions = client.list_sessions(None).await?;
            Ok(FullSyncPayload {
                accounts,
                usage,
                sessions,
            })
        })
    }

    /// Imports the default `google-colab-cli` account into an isolated profile.
    pub fn import_default_cli(
        &self,
        label: Option<String>,
    ) -> Result<AccountProfile, BridgeCallError> {
        self.call(move |client| async move { client.import_default_cli(label).await })
    }

    /// Starts an interactive browser OAuth 2.0 flow.
    pub fn start_oauth(
        &self,
        label: String,
        open_browser: bool,
    ) -> Result<StartOAuthResult, BridgeCallError> {
        self.call(move |client| async move { client.start_oauth(label, open_browser).await })
    }

    /// Exchanges a copied OAuth 2.0 authorization code and saves the profile.
    pub fn complete_oauth(
        &self,
        flow_id: String,
        authorization_code: String,
    ) -> Result<AccountProfile, BridgeCallError> {
        self.call(
            move |client| async move { client.complete_oauth(flow_id, authorization_code).await },
        )
    }

    /// Adds an Application Default Credentials (ADC) account profile.
    pub fn add_adc_account(&self, label: String) -> Result<AccountProfile, BridgeCallError> {
        self.call(move |client| async move { client.add_adc_account(label).await })
    }

    /// Removes an isolated account profile and its keyring credentials.
    pub fn remove_account(
        &self,
        account_id: String,
    ) -> Result<RemoveAccountResult, BridgeCallError> {
        self.call(move |client| async move { client.remove_account(account_id).await })
    }

    /// Allocates a new CPU, GPU, or TPU runtime on the selected account.
    pub fn create_session(
        &self,
        params: CreateSessionParams,
    ) -> Result<CreateSessionResult, BridgeCallError> {
        self.call(move |client| async move { client.create_session(&params).await })
    }

    /// Terminates and unassigns a single Colab runtime session.
    pub fn stop_session(
        &self,
        account_id: String,
        session: String,
    ) -> Result<StopSessionResult, BridgeCallError> {
        self.call(move |client| async move { client.stop_session(account_id, session).await })
    }

    /// Terminates all active Colab runtime sessions across one or all accounts.
    pub fn stop_all_sessions(
        &self,
        account_id: Option<String>,
    ) -> Result<StopAllSessionsResult, BridgeCallError> {
        self.call(move |client| async move { client.stop_all_sessions(account_id).await })
    }

    /// Restarts the Jupyter kernel for a live Colab session.
    pub fn restart_kernel(
        &self,
        account_id: String,
        session: String,
    ) -> Result<RestartKernelResult, BridgeCallError> {
        self.call(move |client| async move { client.restart_kernel(account_id, session).await })
    }

    /// Returns a lightweight cloneable runtime + client pair so concurrent RPCs
    /// (such as `kernel.execute` and `kernel.interrupt`) never contend on the
    /// outer [`SharedBridge`] mutex.
    pub fn clone_session_handle(&self) -> Result<(Handle, Arc<SidecarClient>), BridgeCallError> {
        let client = self.active_client()?;
        Ok((self.runtime.handle().clone(), client))
    }

    fn active_client(&self) -> Result<Arc<SidecarClient>, BridgeCallError> {
        self.client
            .as_ref()
            .map(Arc::clone)
            .ok_or_else(|| BridgeCallError::plain("sidecar handle is closed"))
    }
}

impl Drop for BridgeHandle {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            info!("Shutting down colab_bridge sidecar on desktop exit");
            if let Err(err) = self.runtime.block_on(client.shutdown()) {
                warn!(%err, "Graceful sidecar shutdown returned error");
            }
        }
    }
}
