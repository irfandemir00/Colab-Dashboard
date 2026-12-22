// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Typed JSON-RPC 2.0 NDJSON protocol definitions shared between the Rust
//! desktop application and the Python `colab_bridge` sidecar process.

pub mod accounts;
pub mod error;
pub mod files;
pub mod kernel;
pub mod methods;
pub mod rpc;
pub mod sessions;
pub mod telemetry;
pub mod vm_ops;

pub use accounts::{
    AccountIdParams, AccountListResult, AccountProfile, AccountQueryError, AccountUsage,
    AddAdcParams, AuthMethod, CompleteOAuthParams, ImportDefaultCliParams, RemoveAccountResult,
    StartOAuthParams, StartOAuthResult, UpdateAccountLabelParams, UsageQueryParams,
    UsageQueryResult,
};
pub use error::{ProtocolError, RpcError, RpcErrorCode};
pub use files::{
    FileTransferDirection, FileTransferProgressEvent, FilesDeleteParams, FilesDeleteResult,
    FilesDownloadParams, FilesDownloadResult, FilesListParams, FilesListResult, FilesMkdirParams,
    FilesMkdirResult, FilesReadTextParams, FilesReadTextResult, FilesUploadParams,
    FilesUploadResult, FilesWriteTextParams, FilesWriteTextResult, RemoteEntryKind,
    RemoteFileEntry,
};
pub use kernel::{
    ExecutionReplyStatus, KernelAttachParams, KernelAttachResult, KernelDetachParams,
    KernelDetachResult, KernelExecuteParams, KernelExecuteResult, KernelExecutionState,
    KernelInterruptParams, KernelInterruptResult, KernelOutputEvent, KernelOutputKind,
    KernelStatusEvent,
};
pub use methods::{
    BridgeMethod, DiagnosticsResult, PingParams, PingResult, SidecarEvent, SidecarLogLevel,
};
pub use rpc::{
    JSONRPC_VERSION, MAX_FRAME_BYTES, RequestId, RpcNotification, RpcRequest, RpcResponse,
    WireMessage, decode_ndjson_line, encode_ndjson_line,
};
pub use sessions::{
    AcceleratorKind, CreateSessionParams, CreateSessionResult, ListSessionsParams,
    ListSessionsResult, MachineShape, QuotaErrorData, QuotaFailureKind, RestartKernelParams,
    RestartKernelResult, SessionInfo, SessionRuntimeStatus, StopAllSessionsParams,
    StopAllSessionsResult, StopSessionParams, StopSessionResult, WebUrlParams, WebUrlResult,
};
pub use telemetry::{
    DEFAULT_TELEMETRY_INTERVAL_SECS, MAX_TELEMETRY_INTERVAL_SECS, MIN_TELEMETRY_INTERVAL_SECS,
    TelemetrySampleEvent, TelemetrySource, TelemetrySubscribeParams, TelemetrySubscribeResult,
    TelemetryUnsubscribeParams, TelemetryUnsubscribeResult,
};
pub use vm_ops::{
    DriveMountParams, DriveMountResult, DriveMountStatus, InstalledPackage, PackageInstallerKind,
    PackageLogEvent, PackagesInstallParams, PackagesInstallResult, PackagesListParams,
    PackagesListResult, ShellExecOneshotParams, ShellExecOneshotResult, SshConnectionInfoParams,
    SshConnectionInfoResult, SshGenerateKeyParams, SshGenerateKeyResult,
};
