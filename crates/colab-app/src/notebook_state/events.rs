// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Sidecar event pump: subscribes to the broadcast event channel once,
//! routes `kernel_output` payloads to the owning cell, and tracks
//! per-session kernel execution states.

use std::sync::Arc;

use colab_protocol::{KernelOutputEvent, SidecarEvent};
use gpui::Context;

use super::NotebookState;
use crate::bridge::acquire_client;

impl NotebookState {
    fn apply_sidecar_event(&mut self, event: SidecarEvent, cx: &mut Context<Self>) {
        match event {
            SidecarEvent::KernelOutput(output_ev) => {
                self.route_kernel_output(&output_ev);
                cx.notify();
            }
            SidecarEvent::KernelStatus(status_ev) => {
                self.kernel_states
                    .insert((status_ev.account_id, status_ev.session), status_ev.state);
                cx.notify();
            }
            SidecarEvent::Ready { .. }
            | SidecarEvent::Log { .. }
            | SidecarEvent::TelemetrySample(_)
            | SidecarEvent::PackageLog(_)
            | SidecarEvent::FileTransferProgress(_) => {}
        }
    }

    fn route_kernel_output(&mut self, event: &KernelOutputEvent) {
        for doc in &mut self.tabs {
            for cell in &mut doc.cells {
                if cell.id == event.cell_id
                    && (cell.active_stream_id.as_deref() == Some(event.stream_id.as_str())
                        || cell.active_stream_id.is_none())
                {
                    cell.apply_kernel_output(event);
                    doc.dirty = true;
                    return;
                }
            }
        }
    }

    pub(super) fn ensure_event_pump(&mut self, cx: &mut Context<Self>) {
        if self.event_pump_started {
            return;
        }
        self.event_pump_started = true;
        let shared_bridge = Arc::clone(&self.bridge);

        cx.spawn(async move |this, cx| {
            let sub_result = cx
                .background_executor()
                .spawn(async move {
                    let (rt, client) = acquire_client(&shared_bridge)?;
                    Ok::<_, crate::bridge::BridgeCallError>((rt, client.subscribe_events()))
                })
                .await;

            let Ok((rt, mut rx)) = sub_result else {
                let _ = this.update(cx, |state, _| {
                    state.event_pump_started = false;
                });
                return;
            };

            loop {
                let rt_clone = rt.clone();
                let next_event = cx
                    .background_executor()
                    .spawn(async move {
                        let res = rt_clone.block_on(async { rx.recv().await });
                        (rx, res)
                    })
                    .await;

                rx = next_event.0;
                match next_event.1 {
                    Ok(ev) => {
                        let alive = this.update(cx, |state, cx| {
                            state.apply_sidecar_event(ev, cx);
                        });
                        if alive.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }

            let _ = this.update(cx, |state, _| {
                state.event_pump_started = false;
            });
        })
        .detach();
    }
}
