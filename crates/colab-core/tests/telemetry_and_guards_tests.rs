// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Unit and edge-case tests for the telemetry ring buffer, Compute Unit
//! runtime estimator, Idle Auto-Stop scheduler, and alert evaluator.

use colab_core::{
    AlertEvaluator, AlertEvent, AppSettings, GuardAction, IdleAutoStopManager, TelemetryRingBuffer,
    TelemetryStore, estimated_remaining_hours,
};
use colab_protocol::{
    AcceleratorKind, MachineShape, SessionInfo, SessionRuntimeStatus, TelemetrySampleEvent,
    TelemetrySource,
};

fn make_sample(ts: u64, gpu_util: Option<f64>, vram_used: Option<f64>) -> TelemetrySampleEvent {
    TelemetrySampleEvent {
        account_id: "acct-1".to_owned(),
        session: "train-t4".to_owned(),
        timestamp_ms: ts,
        gpu_name: Some("Tesla T4".to_owned()),
        gpu_util_pct: gpu_util,
        vram_used_mb: vram_used,
        vram_total_mb: Some(15_360.0),
        temp_c: Some(64.0),
        ram_used_mb: 4_096.0,
        ram_total_mb: 12_288.0,
        disk_used_gb: 25.0,
        disk_total_gb: 100.0,
        source: TelemetrySource::Ssh,
    }
}

fn make_session(endpoint: &str, name: &str, status: SessionRuntimeStatus) -> SessionInfo {
    SessionInfo {
        account_id: "acct-1".to_owned(),
        account_label: "Personal".to_owned(),
        account_email: Some("user@example.com".to_owned()),
        name: name.to_owned(),
        endpoint: endpoint.to_owned(),
        accelerator: AcceleratorKind::T4,
        variant: "GPU".to_owned(),
        machine_shape: MachineShape::Standard,
        status,
        running_task: None,
        runtime_url: None,
        kernel_id: Some("k-1".to_owned()),
    }
}

#[test]
fn ring_buffer_overwrites_oldest_and_preserves_chronological_order() {
    let mut ring = TelemetryRingBuffer::with_capacity(3);
    assert!(ring.is_empty());
    assert_eq!(ring.latest(), None);

    ring.push(make_sample(1000, Some(10.0), Some(1024.0)));
    ring.push(make_sample(2000, Some(20.0), Some(2048.0)));
    assert_eq!(ring.len(), 2);
    assert_eq!(ring.latest().map(|s| s.timestamp_ms), Some(2000));

    ring.push(make_sample(3000, Some(30.0), Some(3072.0)));
    ring.push(make_sample(4000, Some(40.0), Some(4096.0)));
    ring.push(make_sample(5000, Some(50.0), Some(5120.0)));

    assert_eq!(ring.len(), 3);
    assert_eq!(ring.capacity(), 3);
    let timestamps: Vec<u64> = ring.iter().map(|s| s.timestamp_ms).collect();
    assert_eq!(timestamps, vec![3000, 4000, 5000]);
    assert_eq!(ring.latest().map(|s| s.timestamp_ms), Some(5000));

    ring.clear();
    assert!(ring.is_empty());
    assert_eq!(ring.iter().count(), 0);
}

#[test]
fn ring_buffer_zero_capacity_clamps_to_one_and_store_isolates_sessions() {
    let mut tiny = TelemetryRingBuffer::with_capacity(0);
    assert_eq!(tiny.capacity(), 1);
    tiny.push(make_sample(10, Some(5.0), Some(512.0)));
    tiny.push(make_sample(20, Some(15.0), Some(1024.0)));
    assert_eq!(tiny.len(), 1);
    assert_eq!(tiny.latest().map(|s| s.timestamp_ms), Some(20));

    let mut store = TelemetryStore::with_capacity(4);
    store.record(make_sample(100, Some(77.0), Some(8192.0)));
    assert_eq!(
        store.latest("acct-1", "train-t4").map(|s| s.timestamp_ms),
        Some(100)
    );
    store.remove_session("acct-1", "train-t4");
    assert!(store.history("acct-1", "train-t4").is_none());
}

#[test]
fn remaining_hours_handles_zero_negative_and_normal_burn_rates() {
    assert_eq!(estimated_remaining_hours(50.0, 0.0), None);
    assert_eq!(estimated_remaining_hours(50.0, -1.0), None);
    assert_eq!(estimated_remaining_hours(f64::NAN, 2.0), None);
    assert_eq!(estimated_remaining_hours(-5.0, 2.0), Some(0.0));
    assert_eq!(estimated_remaining_hours(0.0, 2.0), Some(0.0));
    assert_eq!(estimated_remaining_hours(100.0, 2.5), Some(40.0));
}

#[test]
fn idle_autostop_warns_at_60s_then_triggers_and_resets_when_busy() {
    let mut manager = IdleAutoStopManager::new(true, 15, 60);
    let sess = make_session("ep-1", "train-t4", SessionRuntimeStatus::Idle);
    let t0 = 1_000_000_u64;

    manager.sync_sessions(std::slice::from_ref(&sess), t0);
    assert_eq!(manager.remaining_secs("ep-1", t0), Some(900));

    // At 13m 59s idle (61s remaining): no warning yet.
    assert!(manager.tick(t0 + 839 * 1000).is_empty());

    // At 14m 05s idle (55s remaining): emits single warning.
    let warn_actions = manager.tick(t0 + 845 * 1000);
    assert_eq!(
        warn_actions,
        vec![GuardAction::WarnIdleAutoStop {
            account_id: "acct-1".to_owned(),
            session: "train-t4".to_owned(),
            endpoint: "ep-1".to_owned(),
            remaining_secs: 55,
        }]
    );
    // Repeated tick inside warning window must not duplicate warning.
    assert!(manager.tick(t0 + 860 * 1000).is_empty());

    // Kernel becomes busy: resets timer and clears warning latch.
    manager.mark_kernel_state("acct-1", "train-t4", true, t0 + 870 * 1000);
    assert_eq!(manager.remaining_secs("ep-1", t0 + 875 * 1000), None);
    assert!(manager.tick(t0 + 950 * 1000).is_empty());

    // Kernel returns to idle and runs full 15m timeout -> triggers stop once.
    let t1 = t0 + 1_000_000;
    manager.mark_kernel_state("acct-1", "train-t4", false, t1);
    let stop_actions = manager.tick(t1 + 900 * 1000);
    assert_eq!(
        stop_actions,
        vec![GuardAction::ExecuteIdleAutoStop {
            account_id: "acct-1".to_owned(),
            session: "train-t4".to_owned(),
            endpoint: "ep-1".to_owned(),
        }]
    );
    assert!(manager.tick(t1 + 905 * 1000).is_empty());
}

#[test]
fn idle_autostop_supports_session_override_and_exemption() {
    let mut manager = IdleAutoStopManager::new(false, 30, 60);
    let sess = make_session("ep-2", "eval-l4", SessionRuntimeStatus::Idle);
    manager.sync_sessions(&[sess], 0);
    assert_eq!(manager.effective_timeout_mins("ep-2"), None);
    assert!(manager.tick(3_600_000).is_empty());

    // Override enables 5m timeout even when global auto-stop is off.
    manager.set_session_override("ep-2".to_owned(), Some(5));
    assert_eq!(manager.effective_timeout_mins("ep-2"), Some(5));
    let actions = manager.tick(300 * 1000);
    assert_eq!(actions.len(), 1);
    assert!(matches!(
        actions[0],
        GuardAction::ExecuteIdleAutoStop { .. }
    ));

    // Explicit None override exempts session even when global auto-stop is on.
    manager.enabled = true;
    manager.set_session_override("ep-2".to_owned(), None);
    assert_eq!(manager.effective_timeout_mins("ep-2"), None);
}

#[test]
fn alert_evaluator_vram_hysteresis_and_cell_events() {
    let mut eval = AlertEvaluator::new(95.0, 15);

    // 95% triggers once.
    let high = make_sample(1, Some(90.0), Some(14_592.0));
    assert!(matches!(
        eval.evaluate_telemetry(&high),
        Some(AlertEvent::VramHigh { .. })
    ));
    // Staying at 96% does not re-trigger.
    let still_high = make_sample(2, Some(90.0), Some(14_750.0));
    assert_eq!(eval.evaluate_telemetry(&still_high), None);
    // Dropping to 90% stays latched above 85% hysteresis.
    let mid = make_sample(3, Some(60.0), Some(13_824.0));
    assert_eq!(eval.evaluate_telemetry(&mid), None);
    // Dropping below 85% re-arms the alert.
    let low = make_sample(4, Some(20.0), Some(10_000.0));
    assert_eq!(eval.evaluate_telemetry(&low), None);
    assert!(matches!(
        eval.evaluate_telemetry(&high),
        Some(AlertEvent::VramHigh { .. })
    ));

    // Short cell (10s) does not notify; long cell (18s) notifies; errors always notify.
    assert_eq!(eval.evaluate_cell_finished("train-t4", 10_000, None), None);
    assert_eq!(
        eval.evaluate_cell_finished("train-t4", 18_500, None),
        Some(AlertEvent::LongCellCompleted {
            session: "train-t4".to_owned(),
            duration_secs: 18,
        })
    );
    assert_eq!(
        eval.evaluate_cell_finished("train-t4", 500, Some("RuntimeError: OOM")),
        Some(AlertEvent::CellFailed {
            session: "train-t4".to_owned(),
            error_summary: "RuntimeError: OOM".to_owned(),
        })
    );

    let disc = eval.evaluate_session_disconnected("acct-1", "train-t4");
    assert_eq!(
        disc,
        AlertEvent::SessionDisconnected {
            account_id: "acct-1".to_owned(),
            session: "train-t4".to_owned(),
        }
    );
}

#[test]
fn settings_backward_compatible_with_legacy_json() -> Result<(), Box<dyn std::error::Error>> {
    let legacy_json = r#"{"theme":"dark","language":"tr"}"#;
    let parsed: AppSettings = serde_json::from_str(legacy_json)?;
    assert_eq!(parsed.telemetry_interval_secs, 3);
    assert!(parsed.idle_autostop_enabled);
    assert_eq!(parsed.idle_autostop_minutes, 30);
    assert!(parsed.notifications_enabled);
    assert_eq!(parsed.long_cell_notify_secs, 15);
    assert_eq!(parsed.vram_alert_threshold_pct, 95);
    Ok(())
}
