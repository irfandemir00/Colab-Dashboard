// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Telemetry subscription RPC helpers for [`SidecarClient`].

use colab_protocol::{
    BridgeMethod, TelemetrySubscribeParams, TelemetrySubscribeResult, TelemetryUnsubscribeParams,
    TelemetryUnsubscribeResult,
};

use super::{STANDARD_RPC_TIMEOUT, SidecarClient};
use crate::error::CoreError;

impl SidecarClient {
    /// Subscribes to periodic non-blocking hardware telemetry for a Colab session.
    pub async fn telemetry_subscribe(
        &self,
        params: &TelemetrySubscribeParams,
    ) -> Result<TelemetrySubscribeResult, CoreError> {
        self.call_typed(
            BridgeMethod::TelemetrySubscribe.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }

    /// Stops periodic hardware telemetry for a specific session or all sessions.
    pub async fn telemetry_unsubscribe(
        &self,
        params: &TelemetryUnsubscribeParams,
    ) -> Result<TelemetryUnsubscribeResult, CoreError> {
        self.call_typed(
            BridgeMethod::TelemetryUnsubscribe.as_str(),
            Some(params),
            STANDARD_RPC_TIMEOUT,
        )
        .await
    }
}
