// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Unit and edge-case tests for the `colab-protocol` JSON-RPC 2.0 NDJSON codec.

use std::collections::BTreeMap;

use colab_protocol::{
    AcceleratorKind, AccountListResult, AccountProfile, AccountQueryError, AccountUsage,
    AuthMethod, BridgeMethod, CreateSessionParams, DiagnosticsResult, DriveMountParams,
    DriveMountResult, DriveMountStatus, ExecutionReplyStatus, FileTransferDirection,
    FileTransferProgressEvent, FilesListParams, FilesListResult, InstalledPackage, JSONRPC_VERSION,
    KernelAttachParams, KernelAttachResult, KernelExecuteParams, KernelExecuteResult,
    KernelExecutionState, KernelInterruptParams, KernelOutputEvent, KernelOutputKind,
    KernelStatusEvent, ListSessionsResult, MAX_FRAME_BYTES, MachineShape, PackageInstallerKind,
    PackageLogEvent, PackagesInstallParams, PackagesInstallResult, PingParams, PingResult,
    ProtocolError, QuotaErrorData, QuotaFailureKind, RemoteEntryKind, RemoteFileEntry, RequestId,
    RpcError, RpcErrorCode, RpcRequest, RpcResponse, SessionInfo, SessionRuntimeStatus,
    ShellExecOneshotParams, ShellExecOneshotResult, SidecarEvent, SidecarLogLevel,
    SshConnectionInfoResult, SshGenerateKeyResult, TelemetrySampleEvent, TelemetrySource,
    TelemetrySubscribeParams, TelemetrySubscribeResult, TelemetryUnsubscribeParams,
    TelemetryUnsubscribeResult, UsageQueryResult, WireMessage, decode_ndjson_line,
    encode_ndjson_line,
};
use serde_json::json;

#[test]
fn request_encodes_as_single_ndjson_line() -> Result<(), Box<dyn std::error::Error>> {
    let params = PingParams {
        nonce: Some("abc-123".to_owned()),
    };
    let req = RpcRequest::new(
        RequestId(7),
        BridgeMethod::BridgePing.as_str(),
        Some(&params),
    )?;
    let line = encode_ndjson_line(&req)?;
    assert!(line.ends_with('\n'));
    assert_eq!(line.matches('\n').count(), 1);

    let parsed: RpcRequest = serde_json::from_str(line.trim())?;
    assert_eq!(parsed.jsonrpc, JSONRPC_VERSION);
    assert_eq!(parsed.id, RequestId(7));
    assert_eq!(parsed.method, "bridge.ping");
    assert_eq!(parsed.params, Some(json!({ "nonce": "abc-123" })));
    Ok(())
}

#[test]
fn decodes_valid_success_and_error_responses() -> Result<(), Box<dyn std::error::Error>> {
    let ok_line = r#"{"jsonrpc":"2.0","id":42,"result":{"status":"pong","protocol_version":"0.1.0","pid":999,"nonce":"n1"}}"#;
    let decoded = decode_ndjson_line(ok_line)?;
    let WireMessage::Response(response) = decoded else {
        return Err("expected response message".into());
    };
    assert_eq!(response.id, RequestId(42));
    let payload = response.into_result()?;
    let result_val = payload.map_err(|err| err.message)?;
    let ping: PingResult = serde_json::from_value(result_val)?;
    assert_eq!(ping.status, "pong");
    assert_eq!(ping.pid, 999);
    assert_eq!(ping.nonce.as_deref(), Some("n1"));

    let err_line =
        r#"{"jsonrpc":"2.0","id":43,"error":{"code":-32601,"message":"unknown method"}}"#;
    let decoded_err = decode_ndjson_line(err_line)?;
    let WireMessage::Response(err_resp) = decoded_err else {
        return Err("expected error response".into());
    };
    let inner = err_resp.into_result()?;
    assert_eq!(
        inner,
        Err(RpcError::new(
            RpcErrorCode::METHOD_NOT_FOUND,
            "unknown method"
        ))
    );
    Ok(())
}

#[test]
fn decodes_notification_and_sidecar_event() -> Result<(), Box<dyn std::error::Error>> {
    let line = r#"{"jsonrpc":"2.0","method":"bridge.event","params":{"event":"ready","data":{"pid":1234,"protocol_version":"0.1.0"}}}"#;
    let decoded = decode_ndjson_line(line)?;
    let WireMessage::Notification(notif) = decoded else {
        return Err("expected notification".into());
    };
    assert_eq!(notif.method, "bridge.event");
    let raw_params = notif.params.ok_or("missing params")?;
    let event: SidecarEvent = serde_json::from_value(raw_params)?;
    assert_eq!(
        event,
        SidecarEvent::Ready {
            pid: 1234,
            protocol_version: "0.1.0".to_owned(),
        }
    );

    let log_event = SidecarEvent::Log {
        level: SidecarLogLevel::Warn,
        message: "ssh unavailable".to_owned(),
    };
    let roundtrip: SidecarEvent = serde_json::from_value(serde_json::to_value(&log_event)?)?;
    assert_eq!(roundtrip, log_event);
    Ok(())
}

#[test]
fn rejects_empty_invalid_version_and_ambiguous_envelopes() {
    assert!(matches!(
        decode_ndjson_line("   \r\n"),
        Err(ProtocolError::EmptyFrame)
    ));
    assert!(matches!(
        decode_ndjson_line(r#"{"jsonrpc":"1.0","id":1,"result":true}"#),
        Err(ProtocolError::UnsupportedVersion { .. })
    ));
    // Both result and error present.
    assert!(matches!(
        decode_ndjson_line(
            r#"{"jsonrpc":"2.0","id":1,"result":true,"error":{"code":-32603,"message":"fail"}}"#
        ),
        Err(ProtocolError::InvalidResponseEnvelope)
    ));
    // Neither result nor error present.
    assert!(matches!(
        decode_ndjson_line(r#"{"jsonrpc":"2.0","id":1}"#),
        Err(ProtocolError::InvalidResponseEnvelope)
    ));
    // Neither id nor method present.
    assert!(matches!(
        decode_ndjson_line(r#"{"jsonrpc":"2.0"}"#),
        Err(ProtocolError::InvalidResponseEnvelope)
    ));
    // Malformed JSON.
    assert!(matches!(
        decode_ndjson_line("{not-json"),
        Err(ProtocolError::Json(_))
    ));
}

#[test]
fn rejects_oversize_frame() {
    let huge = "a".repeat(MAX_FRAME_BYTES + 1);
    assert!(matches!(
        decode_ndjson_line(&huge),
        Err(ProtocolError::FrameTooLarge { .. })
    ));
}

#[test]
fn diagnostics_roundtrip_and_invalid_response_envelope() -> Result<(), Box<dyn std::error::Error>> {
    let diag = DiagnosticsResult {
        python_version: "3.12.10".to_owned(),
        python_executable: "C:/Python312/python.exe".to_owned(),
        colab_cli_version: Some("0.8.1".to_owned()),
        colab_cli_available: true,
        ssh_available: true,
        platform: "Windows-11".to_owned(),
    };
    let encoded = serde_json::to_string(&diag)?;
    let decoded: DiagnosticsResult = serde_json::from_str(&encoded)?;
    assert_eq!(decoded, diag);

    let malformed = RpcResponse {
        jsonrpc: JSONRPC_VERSION.to_owned(),
        id: RequestId(9),
        result: None,
        error: None,
    };
    assert!(matches!(
        malformed.into_result(),
        Err(ProtocolError::InvalidResponseEnvelope)
    ));
    Ok(())
}

#[test]
fn accounts_and_usage_payloads_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    let profile = AccountProfile {
        id: "prof-1".to_owned(),
        label: "Personal".to_owned(),
        email: Some("alice@example.com".to_owned()),
        auth_method: AuthMethod::OAuth2,
        imported_from_default_cli: true,
        created_at: "2026-12-22T18:00:00Z".to_owned(),
    };
    let list = AccountListResult {
        accounts: vec![profile],
        default_cli_available: true,
    };
    let decoded_list: AccountListResult = serde_json::from_str(&serde_json::to_string(&list)?)?;
    assert_eq!(decoded_list, list);
    assert_eq!(AuthMethod::Adc.badge_label(), "ADC");

    let usage = UsageQueryResult {
        usages: vec![AccountUsage {
            account_id: "prof-1".to_owned(),
            paid_compute_units_balance: 98.45,
            consumption_rate_hourly: 1.96,
            assignments_count: 1,
        }],
        errors: vec![AccountQueryError {
            account_id: "prof-2".to_owned(),
            message: "token expired".to_owned(),
        }],
    };
    let decoded_usage: UsageQueryResult = serde_json::from_str(&serde_json::to_string(&usage)?)?;
    assert_eq!(decoded_usage, usage);
    Ok(())
}

#[test]
fn session_and_quota_payloads_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    let create = CreateSessionParams {
        account_id: "prof-1".to_owned(),
        name: Some("train-t4".to_owned()),
        accelerator: AcceleratorKind::T4,
        high_mem: true,
    };
    let req = RpcRequest::new(
        RequestId(101),
        BridgeMethod::SessionsCreate.as_str(),
        Some(&create),
    )?;
    assert_eq!(req.method, "sessions.create");
    assert!(AcceleratorKind::L4.is_high_mem_only());
    assert!(!AcceleratorKind::T4.is_high_mem_only());
    assert!(!AcceleratorKind::Cpu.is_accelerated());

    let listed = ListSessionsResult {
        sessions: vec![SessionInfo {
            account_id: "prof-1".to_owned(),
            account_label: "Personal".to_owned(),
            account_email: Some("alice@example.com".to_owned()),
            name: "train-t4".to_owned(),
            endpoint: "m-s-abc123".to_owned(),
            accelerator: AcceleratorKind::T4,
            variant: "GPU".to_owned(),
            machine_shape: MachineShape::HighRam,
            status: SessionRuntimeStatus::Idle,
            running_task: None,
            runtime_url: Some("https://runtime.example.com".to_owned()),
            kernel_id: Some("k-1".to_owned()),
        }],
        errors: Vec::new(),
    };
    let decoded_sessions: ListSessionsResult =
        serde_json::from_str(&serde_json::to_string(&listed)?)?;
    assert_eq!(decoded_sessions, listed);

    let quota = QuotaErrorData {
        kind: QuotaFailureKind::TooManyAssignments,
        http_status: Some(412),
        accelerator: Some("A100".to_owned()),
    };
    let decoded_quota: QuotaErrorData = serde_json::from_str(&serde_json::to_string(&quota)?)?;
    assert_eq!(decoded_quota, quota);
    Ok(())
}

#[test]
fn kernel_rpc_and_streaming_events_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    let attach = KernelAttachParams {
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
    };
    let req = RpcRequest::new(
        RequestId(201),
        BridgeMethod::KernelAttach.as_str(),
        Some(&attach),
    )?;
    assert_eq!(req.method, "kernel.attach");

    let attach_res = KernelAttachResult {
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
        kernel_id: Some("k-42".to_owned()),
        status: KernelExecutionState::Idle,
    };
    let decoded_attach: KernelAttachResult =
        serde_json::from_str(&serde_json::to_string(&attach_res)?)?;
    assert_eq!(decoded_attach, attach_res);

    let exec_params = KernelExecuteParams {
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
        stream_id: "stream-1".to_owned(),
        cell_id: "cell-1".to_owned(),
        code: "print('hi')".to_owned(),
        timeout_secs: Some(30.0),
    };
    let exec_req = RpcRequest::new(
        RequestId(202),
        BridgeMethod::KernelExecute.as_str(),
        Some(&exec_params),
    )?;
    assert_eq!(exec_req.method, "kernel.execute");

    let exec_res = KernelExecuteResult {
        stream_id: "stream-1".to_owned(),
        cell_id: "cell-1".to_owned(),
        status: ExecutionReplyStatus::Ok,
        execution_count: Some(3),
        duration_ms: 145,
        error_name: None,
        error_value: None,
    };
    let decoded_exec: KernelExecuteResult =
        serde_json::from_str(&serde_json::to_string(&exec_res)?)?;
    assert_eq!(decoded_exec, exec_res);

    let interrupt = KernelInterruptParams {
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
    };
    let int_req = RpcRequest::new(
        RequestId(203),
        BridgeMethod::KernelInterrupt.as_str(),
        Some(&interrupt),
    )?;
    assert_eq!(int_req.method, "kernel.interrupt");

    let mut data = BTreeMap::new();
    data.insert("image/png".to_owned(), json!("iVBORw0KGgo="));
    let out_event = SidecarEvent::KernelOutput(Box::new(KernelOutputEvent {
        stream_id: "stream-1".to_owned(),
        cell_id: "cell-1".to_owned(),
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
        kind: KernelOutputKind::DisplayData,
        text: None,
        data,
        metadata: Some(json!({"image/png": {"width": 640}})),
        execution_count: None,
        ename: None,
        evalue: None,
        traceback: Vec::new(),
        wait: false,
    }));
    let roundtrip_out: SidecarEvent = serde_json::from_value(serde_json::to_value(&out_event)?)?;
    assert_eq!(roundtrip_out, out_event);

    let status_event = SidecarEvent::KernelStatus(KernelStatusEvent {
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
        state: KernelExecutionState::Busy,
    });
    let roundtrip_status: SidecarEvent =
        serde_json::from_value(serde_json::to_value(&status_event)?)?;
    assert_eq!(roundtrip_status, status_event);
    Ok(())
}

#[test]
fn telemetry_rpc_and_sample_event_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    let sub = TelemetrySubscribeParams {
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
        interval_secs: 2.5,
    };
    let req = RpcRequest::new(
        RequestId(301),
        BridgeMethod::TelemetrySubscribe.as_str(),
        Some(&sub),
    )?;
    assert_eq!(req.method, "telemetry.subscribe");

    let sub_res = TelemetrySubscribeResult {
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
        interval_secs: 2.5,
        subscribed: true,
    };
    let decoded_sub: TelemetrySubscribeResult =
        serde_json::from_str(&serde_json::to_string(&sub_res)?)?;
    assert_eq!(decoded_sub, sub_res);

    let unsub = TelemetryUnsubscribeParams {
        account_id: Some("prof-1".to_owned()),
        session: Some("train-t4".to_owned()),
    };
    let unsub_req = RpcRequest::new(
        RequestId(302),
        BridgeMethod::TelemetryUnsubscribe.as_str(),
        Some(&unsub),
    )?;
    assert_eq!(unsub_req.method, "telemetry.unsubscribe");

    let unsub_res = TelemetryUnsubscribeResult {
        unsubscribed_count: 1,
    };
    let decoded_unsub: TelemetryUnsubscribeResult =
        serde_json::from_str(&serde_json::to_string(&unsub_res)?)?;
    assert_eq!(decoded_unsub, unsub_res);

    let sample = TelemetrySampleEvent {
        account_id: "prof-1".to_owned(),
        session: "train-t4".to_owned(),
        timestamp_ms: 1_766_400_000_000,
        gpu_name: Some("Tesla T4".to_owned()),
        gpu_util_pct: Some(82.0),
        vram_used_mb: Some(14_592.0),
        vram_total_mb: Some(15_360.0),
        temp_c: Some(68.0),
        ram_used_mb: 6_144.0,
        ram_total_mb: 12_288.0,
        disk_used_gb: 34.5,
        disk_total_gb: 100.0,
        source: TelemetrySource::Ssh,
    };
    assert_eq!(sample.vram_usage_pct(), Some(95.0));
    assert_eq!(sample.ram_usage_pct(), 50.0);
    assert_eq!(sample.disk_usage_pct(), 34.5);
    assert_eq!(TelemetrySource::Ssh.display_label(), "SSH");
    assert_eq!(TelemetrySource::Kernel.display_label(), "Kernel (IDLE)");

    let event = SidecarEvent::TelemetrySample(sample);
    let roundtrip: SidecarEvent = serde_json::from_value(serde_json::to_value(&event)?)?;
    assert_eq!(roundtrip, event);

    // CPU-only sample (no GPU fields, zero-division guard).
    let cpu_sample = TelemetrySampleEvent {
        account_id: "prof-1".to_owned(),
        session: "cpu-box".to_owned(),
        timestamp_ms: 1_766_400_005_000,
        gpu_name: None,
        gpu_util_pct: None,
        vram_used_mb: None,
        vram_total_mb: None,
        temp_c: None,
        ram_used_mb: 0.0,
        ram_total_mb: 0.0,
        disk_used_gb: 0.0,
        disk_total_gb: 0.0,
        source: TelemetrySource::Kernel,
    };
    assert_eq!(cpu_sample.vram_usage_pct(), None);
    assert_eq!(cpu_sample.ram_usage_pct(), 0.0);
    assert_eq!(cpu_sample.disk_usage_pct(), 0.0);
    Ok(())
}

#[test]
fn files_and_vm_ops_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    let list_req = RpcRequest::new(
        RequestId(401),
        BridgeMethod::FilesList.as_str(),
        Some(&FilesListParams {
            account_id: "prof-1".to_owned(),
            session: "gpu-1".to_owned(),
            path: "/content".to_owned(),
        }),
    )?;
    assert_eq!(list_req.method, "files.list");

    let list_res = FilesListResult {
        path: "/content".to_owned(),
        entries: vec![
            RemoteFileEntry {
                name: "sample_data".to_owned(),
                path: "/content/sample_data".to_owned(),
                kind: RemoteEntryKind::Directory,
                size: None,
                last_modified: Some("2026-12-22T20:00:00Z".to_owned()),
                mimetype: None,
            },
            RemoteFileEntry {
                name: "train.py".to_owned(),
                path: "/content/train.py".to_owned(),
                kind: RemoteEntryKind::File,
                size: Some(2048),
                last_modified: None,
                mimetype: Some("text/x-python".to_owned()),
            },
        ],
    };
    let decoded_list: FilesListResult = serde_json::from_str(&serde_json::to_string(&list_res)?)?;
    assert_eq!(decoded_list, list_res);
    assert!(decoded_list.entries[0].kind.is_directory());
    assert!(!decoded_list.entries[1].kind.is_directory());

    let pkg_req = RpcRequest::new(
        RequestId(402),
        BridgeMethod::PackagesInstall.as_str(),
        Some(&PackagesInstallParams {
            account_id: "prof-1".to_owned(),
            session: "gpu-1".to_owned(),
            packages: vec!["einops".to_owned()],
            requirements_text: None,
            stream_id: "pkg-1".to_owned(),
        }),
    )?;
    assert_eq!(pkg_req.method, "packages.install");

    let pkg_res = PackagesInstallResult {
        success: true,
        installer: PackageInstallerKind::Uv,
        exit_code: 0,
        summary: "Installed 1 package".to_owned(),
    };
    assert_eq!(pkg_res.installer.display_label(), "uv");
    assert_eq!(
        serde_json::from_str::<PackagesInstallResult>(&serde_json::to_string(&pkg_res)?)?,
        pkg_res
    );

    let pkg = InstalledPackage {
        name: "torch".to_owned(),
        version: "2.6.0".to_owned(),
    };
    assert_eq!(
        serde_json::from_str::<InstalledPackage>(&serde_json::to_string(&pkg)?)?,
        pkg
    );

    let drive_req = RpcRequest::new(
        RequestId(403),
        BridgeMethod::DriveMount.as_str(),
        Some(&DriveMountParams {
            account_id: "prof-1".to_owned(),
            session: "gpu-1".to_owned(),
            mount_point: "/content/drive".to_owned(),
            force_remount: false,
        }),
    )?;
    assert_eq!(drive_req.method, "drive.mount");

    let drive_res = DriveMountResult {
        status: DriveMountStatus::Mounted,
        mount_point: "/content/drive".to_owned(),
        message: "Mounted at /content/drive".to_owned(),
        auth_url: None,
    };
    assert_eq!(
        serde_json::from_str::<DriveMountResult>(&serde_json::to_string(&drive_res)?)?,
        drive_res
    );

    let ssh_info = SshConnectionInfoResult {
        ssh_available: true,
        has_ssh_key: true,
        ssh_key_path: Some("C:/Users/user/.ssh/id_ed25519.pub".to_owned()),
        can_launch_pty: true,
        program: Some("ssh".to_owned()),
        args: vec!["root@colab-runtime".to_owned()],
        fallback_reason: None,
    };
    assert_eq!(
        serde_json::from_str::<SshConnectionInfoResult>(&serde_json::to_string(&ssh_info)?)?,
        ssh_info
    );

    let keygen = SshGenerateKeyResult {
        created: true,
        public_key_path: "C:/Users/user/.ssh/id_ed25519.pub".to_owned(),
        message: "Generated ed25519 keypair".to_owned(),
    };
    assert_eq!(
        serde_json::from_str::<SshGenerateKeyResult>(&serde_json::to_string(&keygen)?)?,
        keygen
    );

    let shell_req = RpcRequest::new(
        RequestId(404),
        BridgeMethod::ShellExecOneshot.as_str(),
        Some(&ShellExecOneshotParams {
            account_id: "prof-1".to_owned(),
            session: "gpu-1".to_owned(),
            command: "ls -la /content".to_owned(),
            timeout_secs: Some(30.0),
        }),
    )?;
    assert_eq!(shell_req.method, "shell.exec_oneshot");

    let shell_res = ShellExecOneshotResult {
        stdout: "sample_data\n".to_owned(),
        stderr: String::new(),
        exit_code: 0,
        duration_ms: 88,
    };
    assert_eq!(
        serde_json::from_str::<ShellExecOneshotResult>(&serde_json::to_string(&shell_res)?)?,
        shell_res
    );

    let pkg_log_ev = SidecarEvent::PackageLog(PackageLogEvent {
        stream_id: "pkg-1".to_owned(),
        line: "Resolved 1 package in 120ms".to_owned(),
        is_stderr: false,
    });
    assert_eq!(
        serde_json::from_value::<SidecarEvent>(serde_json::to_value(&pkg_log_ev)?)?,
        pkg_log_ev
    );

    let xfer_ev = SidecarEvent::FileTransferProgress(FileTransferProgressEvent {
        transfer_id: "tx-1".to_owned(),
        direction: FileTransferDirection::Upload,
        path: "/content/train.py".to_owned(),
        bytes_done: 1024,
        bytes_total: 2048,
        finished: false,
    });
    assert_eq!(
        serde_json::from_value::<SidecarEvent>(serde_json::to_value(&xfer_ev)?)?,
        xfer_ev
    );
    Ok(())
}
