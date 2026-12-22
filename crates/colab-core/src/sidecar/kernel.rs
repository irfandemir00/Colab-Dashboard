// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Typed persistent Jupyter kernel RPCs on [`SidecarClient`].
//! Attach, execute, interrupt, and detach delegate to the sidecar kernel
//! pool; live cell output is delivered separately as `kernel_output` events.

use colab_protocol::{
    BridgeMethod, KernelAttachParams, KernelAttachResult, KernelDetachParams, KernelDetachResult,
    KernelExecuteParams, KernelExecuteResult, KernelInterruptParams, KernelInterruptResult,
};

use super::{KERNEL_EXECUTION_TIMEOUT, REMOTE_ALLOCATION_TIMEOUT, SidecarClient};
use crate::error::CoreError;

impl SidecarClient {
    /// Attaches to or reuses a persistent remote Jupyter kernel connection.
    pub async fn kernel_attach(
        &self,
        account_id: String,
        session: String,
    ) -> Result<KernelAttachResult, CoreError> {
        let params = KernelAttachParams {
            account_id,
            session,
        };
        self.call_typed(
            BridgeMethod::KernelAttach.as_str(),
            Some(&params),
            REMOTE_ALLOCATION_TIMEOUT,
        )
        .await
    }

    /// Executes Python code in a remote kernel while streaming `kernel_output` events.
    pub async fn kernel_execute(
        &self,
        params: &KernelExecuteParams,
    ) -> Result<KernelExecuteResult, CoreError> {
        self.call_typed(
            BridgeMethod::KernelExecute.as_str(),
            Some(params),
            KERNEL_EXECUTION_TIMEOUT,
        )
        .await
    }

    /// Sends SIGINT to a running cell without terminating the remote Colab VM.
    pub async fn kernel_interrupt(
        &self,
        account_id: String,
        session: String,
    ) -> Result<KernelInterruptResult, CoreError> {
        let params = KernelInterruptParams {
            account_id,
            session,
        };
        self.call_typed(
            BridgeMethod::KernelInterrupt.as_str(),
            Some(&params),
            self.default_timeout,
        )
        .await
    }

    /// Detaches the local WebSocket channel while leaving the remote VM active.
    pub async fn kernel_detach(
        &self,
        account_id: String,
        session: String,
    ) -> Result<KernelDetachResult, CoreError> {
        let params = KernelDetachParams {
            account_id,
            session,
        };
        self.call_typed(
            BridgeMethod::KernelDetach.as_str(),
            Some(&params),
            self.default_timeout,
        )
        .await
    }
}
