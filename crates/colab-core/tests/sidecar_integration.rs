// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! End-to-end integration tests exercising `SidecarClient` against the real
//! Python `colab_bridge` process over stdio NDJSON.

use std::time::Duration;

use colab_core::{CoreError, SidecarClient, discover_sidecar_config};
use colab_protocol::{RpcErrorCode, SidecarEvent, TelemetryUnsubscribeParams};
use tokio::time::timeout;

#[tokio::test]
async fn sidecar_roundtrip_ping_diagnostics_and_clean_shutdown()
-> Result<(), Box<dyn std::error::Error>> {
    let config = discover_sidecar_config()?;
    let client = SidecarClient::spawn(config)?;
    let mut events = client.subscribe_events();

    let ping = client.ping(Some("integration-nonce".to_owned())).await?;
    assert_eq!(ping.status, "pong");
    assert_eq!(ping.nonce.as_deref(), Some("integration-nonce"));
    assert!(ping.pid > 0);

    // If the startup event arrived after subscribe, verify its shape cleanly.
    if let Ok(Ok(SidecarEvent::Ready { pid, .. })) =
        timeout(Duration::from_millis(50), events.recv()).await
    {
        assert_eq!(pid, ping.pid);
    }

    let diag = client.diagnostics().await?;
    assert!(!diag.python_version.is_empty());
    assert!(!diag.python_executable.is_empty());
    assert!(!diag.platform.is_empty());

    // Unknown method must surface as structured METHOD_NOT_FOUND without killing sidecar.
    let err = client
        .call_raw("bridge.does_not_exist", None, Duration::from_secs(5))
        .await;
    match err {
        Err(CoreError::Rpc { error, .. }) => {
            assert_eq!(error.code, RpcErrorCode::METHOD_NOT_FOUND);
        }
        other => return Err(format!("expected METHOD_NOT_FOUND, got {other:?}").into()),
    }

    // Sidecar must remain responsive after an error response.
    let second_ping = client.ping(None).await?;
    assert_eq!(second_ping.status, "pong");

    let unsub = client
        .telemetry_unsubscribe(&TelemetryUnsubscribeParams::default())
        .await?;
    assert_eq!(unsub.unsubscribed_count, 0);

    client.shutdown().await?;
    Ok(())
}
