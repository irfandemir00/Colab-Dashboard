// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Background stdio reader loops for the Python sidecar child process.
//! The stdout loop correlates JSON-RPC responses by request id and fans
//! notifications out to event subscribers; the stderr loop forwards child
//! log lines to structured tracing without polluting the NDJSON stream.

use colab_protocol::{SidecarEvent, WireMessage, decode_ndjson_line};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{ChildStderr, ChildStdout};
use tokio::sync::broadcast;
use tracing::{debug, error, warn};

use super::PendingMap;

pub(super) async fn run_stdout_loop(
    stdout: ChildStdout,
    pending: PendingMap,
    events_tx: broadcast::Sender<SidecarEvent>,
) {
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => {
                debug!("Sidecar stdout reached EOF");
                break;
            }
            Ok(_) => match decode_ndjson_line(&line) {
                Ok(WireMessage::Response(resp)) => {
                    let sender = {
                        let mut map = pending.lock().await;
                        map.remove(&resp.id)
                    };
                    if let Some(tx) = sender {
                        let _ = tx.send(resp);
                    } else {
                        warn!(id = resp.id.0, "Received response for unknown request id");
                    }
                }
                Ok(WireMessage::Notification(notif)) => {
                    if let Some(params) = notif.params {
                        match serde_json::from_value::<SidecarEvent>(params) {
                            Ok(event) => {
                                let _ = events_tx.send(event);
                            }
                            Err(err) => {
                                warn!(method = %notif.method, %err, "Failed to parse sidecar event");
                            }
                        }
                    }
                }
                Err(err) => {
                    warn!(%err, "Dropped malformed NDJSON line from sidecar stdout");
                }
            },
            Err(err) => {
                error!(%err, "Error reading sidecar stdout stream");
                break;
            }
        }
    }

    // Fail all remaining in-flight waiters immediately when stdout closes.
    let mut map = pending.lock().await;
    map.clear();
}

pub(super) async fn run_stderr_loop(stderr: ChildStderr) {
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim_end();
                if !trimmed.is_empty() {
                    debug!(target: "colab_bridge_stderr", "{trimmed}");
                }
            }
            Err(err) => {
                warn!(%err, "Error reading sidecar stderr stream");
                break;
            }
        }
    }
}
