// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Async stdio JSON-RPC 2.0 client managing the Python `colab_bridge` child
//! process with deterministic RAII cleanup.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use colab_protocol::{
    BridgeMethod, DiagnosticsResult, PingParams, PingResult, RequestId, RpcRequest, RpcResponse,
    SidecarEvent, encode_ndjson_line,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tracing::{info, warn};

use crate::discovery::SidecarLaunchConfig;
use crate::error::CoreError;

mod accounts;
mod files;
mod io;
mod kernel;
mod sessions;
mod telemetry;
mod vm_ops;

/// Capacity of the asynchronous sidecar event broadcast channel.
const EVENT_CHANNEL_CAPACITY: usize = 1024;

/// Standard deadline for accounts, sessions, and kernel bookkeeping RPCs.
const STANDARD_RPC_TIMEOUT: Duration = Duration::from_secs(30);

/// Extended timeout applied to remote VM allocation and kernel restart RPCs.
const REMOTE_ALLOCATION_TIMEOUT: Duration = Duration::from_secs(90);

/// Generous ceiling for long-running cell executions (6 hours).
const KERNEL_EXECUTION_TIMEOUT: Duration = Duration::from_secs(6 * 3600);

/// Grace period granted to the sidecar to exit after `bridge.shutdown`.
const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(2);

/// Windows process creation flag preventing a transient console window when
/// spawning the sidecar from a desktop GUI subsystem binary.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type PendingMap = Arc<Mutex<HashMap<RequestId, oneshot::Sender<RpcResponse>>>>;

/// Async client owning a single Python `colab_bridge` sidecar child process.
///
/// Correlates concurrent JSON-RPC requests over `stdin`/`stdout` NDJSON frames,
/// publishes unsolicited [`SidecarEvent`] notifications through a broadcast
/// channel, and guarantees child process termination on [`SidecarClient::shutdown`]
/// or [`Drop`].
pub struct SidecarClient {
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    child: Arc<Mutex<Option<Child>>>,
    child_pid: Option<u32>,
    pending: PendingMap,
    next_id: AtomicU64,
    events_tx: broadcast::Sender<SidecarEvent>,
    default_timeout: Duration,
    stdout_task: Option<JoinHandle<()>>,
    stderr_task: Option<JoinHandle<()>>,
}

impl SidecarClient {
    /// Spawns the configured Python sidecar and starts background I/O readers.
    ///
    /// Configures `PYTHONUTF8=1`, `PYTHONUNBUFFERED=1`, and `PYTHONPATH` pointing
    /// at `config.sidecar_root` so the bridge executes reliably across locales.
    /// Sets `kill_on_drop(true)` on the child process as a safety net against
    /// orphaned background processes.
    pub fn spawn(config: SidecarLaunchConfig) -> Result<Self, CoreError> {
        let mut command = Command::new(&config.program);
        command
            .args(&config.args)
            .current_dir(&config.sidecar_root)
            .env("PYTHONUTF8", "1")
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONPATH", &config.sidecar_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command.spawn().map_err(|source| CoreError::SpawnFailed {
            program: config.program.display().to_string(),
            source,
        })?;

        let child_pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or(CoreError::MissingStdioPipe { pipe: "stdin" })?;
        let stdout = child
            .stdout
            .take()
            .ok_or(CoreError::MissingStdioPipe { pipe: "stdout" })?;
        let stderr = child
            .stderr
            .take()
            .ok_or(CoreError::MissingStdioPipe { pipe: "stderr" })?;

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);

        let stdout_task = tokio::spawn(io::run_stdout_loop(
            stdout,
            Arc::clone(&pending),
            events_tx.clone(),
        ));
        let stderr_task = tokio::spawn(io::run_stderr_loop(stderr));

        info!(pid = ?child_pid, sidecar_root = %config.sidecar_root.display(), "Spawned colab_bridge sidecar");

        Ok(Self {
            stdin: Arc::new(Mutex::new(Some(stdin))),
            child: Arc::new(Mutex::new(Some(child))),
            child_pid,
            pending,
            next_id: AtomicU64::new(1),
            events_tx,
            default_timeout: config.default_timeout,
            stdout_task: Some(stdout_task),
            stderr_task: Some(stderr_task),
        })
    }

    /// Returns the OS process ID of the running sidecar child, if available.
    pub fn child_pid(&self) -> Option<u32> {
        self.child_pid
    }

    /// Subscribes to asynchronous [`SidecarEvent`] notifications pushed by the
    /// sidecar (such as startup readiness and structured runtime logs).
    pub fn subscribe_events(&self) -> broadcast::Receiver<SidecarEvent> {
        self.events_tx.subscribe()
    }

    /// Sends a `bridge.ping` health check and returns the verified pong payload.
    pub async fn ping(&self, nonce: Option<String>) -> Result<PingResult, CoreError> {
        let params = PingParams { nonce };
        self.call_typed(
            BridgeMethod::BridgePing.as_str(),
            Some(&params),
            self.default_timeout,
        )
        .await
    }

    /// Queries the sidecar for local Python, `google-colab-cli`, and SSH
    /// environment diagnostics.
    pub async fn diagnostics(&self) -> Result<DiagnosticsResult, CoreError> {
        self.call_typed::<(), DiagnosticsResult>(
            BridgeMethod::BridgeDiagnostics.as_str(),
            None,
            self.default_timeout,
        )
        .await
    }

    /// Executes a typed JSON-RPC 2.0 call and deserializes the return value.
    pub async fn call_typed<P, R>(
        &self,
        method: &str,
        params: Option<&P>,
        request_timeout: Duration,
    ) -> Result<R, CoreError>
    where
        P: Serialize,
        R: DeserializeOwned,
    {
        let encoded_params = match params {
            Some(value) => {
                Some(serde_json::to_value(value).map_err(colab_protocol::ProtocolError::from)?)
            }
            None => None,
        };
        let raw_result = self
            .call_raw(method, encoded_params, request_timeout)
            .await?;
        serde_json::from_value(raw_result).map_err(|source| CoreError::ResultDeserialization {
            method: method.to_owned(),
            source,
        })
    }

    /// Executes an untyped JSON-RPC 2.0 call with deadline enforcement.
    ///
    /// Automatically cleans up the pending correlation entry if writing fails
    /// or the request times out so the internal map never leaks memory.
    pub async fn call_raw(
        &self,
        method: &str,
        params: Option<Value>,
        request_timeout: Duration,
    ) -> Result<Value, CoreError> {
        let id = RequestId(self.next_id.fetch_add(1, Ordering::Relaxed));
        let request = RpcRequest::new(id, method, params.as_ref())?;
        let frame = encode_ndjson_line(&request)?;

        let (tx, rx) = oneshot::channel();
        {
            let mut map = self.pending.lock().await;
            map.insert(id, tx);
        }

        if let Err(err) = self.write_frame(&frame).await {
            let mut map = self.pending.lock().await;
            map.remove(&id);
            return Err(err);
        }

        let response = match timeout(request_timeout, rx).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => return Err(CoreError::SidecarClosed),
            Err(_) => {
                let mut map = self.pending.lock().await;
                map.remove(&id);
                return Err(CoreError::Timeout {
                    method: method.to_owned(),
                    timeout: request_timeout,
                });
            }
        };

        match response.into_result()? {
            Ok(value) => Ok(value),
            Err(error) => Err(CoreError::Rpc {
                method: method.to_owned(),
                error: Box::new(error),
            }),
        }
    }

    /// Gracefully shuts down the sidecar via `bridge.shutdown`, closing `stdin`
    /// and force-terminating the process if it does not exit within the grace
    /// window.
    pub async fn shutdown(&self) -> Result<(), CoreError> {
        let _ = self
            .call_raw(
                BridgeMethod::BridgeShutdown.as_str(),
                None,
                SHUTDOWN_GRACE_PERIOD,
            )
            .await;

        {
            let mut stdin_guard = self.stdin.lock().await;
            stdin_guard.take();
        }

        let mut child_guard = self.child.lock().await;
        if let Some(child) = child_guard.as_mut() {
            match timeout(SHUTDOWN_GRACE_PERIOD, child.wait()).await {
                Ok(Ok(status)) => {
                    info!(pid = ?self.child_pid, %status, "Sidecar exited cleanly");
                }
                Ok(Err(err)) => {
                    warn!(pid = ?self.child_pid, %err, "Failed waiting for sidecar exit; killing");
                    let _ = child.kill().await;
                }
                Err(_) => {
                    warn!(pid = ?self.child_pid, "Sidecar did not exit within grace period; killing");
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }
            }
            child_guard.take();
        }
        Ok(())
    }

    async fn write_frame(&self, frame: &str) -> Result<(), CoreError> {
        let mut stdin_guard = self.stdin.lock().await;
        let Some(stdin) = stdin_guard.as_mut() else {
            return Err(CoreError::SidecarClosed);
        };
        stdin.write_all(frame.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }
}

impl Drop for SidecarClient {
    fn drop(&mut self) {
        if let Some(task) = self.stdout_task.take() {
            task.abort();
        }
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
        if let Ok(mut stdin_guard) = self.stdin.try_lock() {
            stdin_guard.take();
        }
        if let Ok(mut child_guard) = self.child.try_lock()
            && let Some(mut child) = child_guard.take()
        {
            let _ = child.start_kill();
        }
    }
}
