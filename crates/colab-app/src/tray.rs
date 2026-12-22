// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Windows System Tray icon, context menu, and native Toast notifications.
//!
//! Runs a lightweight, zero-unsafe STA PowerShell WinForms/WinRT helper on
//! Windows communicating over NDJSON `stdin`/`stdout`. On `Drop`, sends a
//! graceful quit command so the tray icon is immediately removed without
//! leaving ghost entries in the Windows notification area.

use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

/// Windows process creation flag suppressing console window flashes.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Severity level for native desktop toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToastLevel {
    /// Informational notification.
    Info,
    /// Successful completion notification.
    Success,
    /// Actionable warning (for example, VRAM >= 95% or Auto-Stop countdown).
    Warning,
    /// Failure or unexpected disconnection alert.
    Error,
}

/// User-initiated action emitted by the native system tray icon or menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum TrayEvent {
    /// Restore and focus the main desktop window.
    Restore,
    /// Stop all active Colab VMs across all connected accounts.
    StopAll,
    /// Quit the desktop application.
    Quit,
}

/// Localized labels and live counters rendered inside the system tray menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrayMenuSnapshot {
    /// Hover tooltip text shown over the tray icon (truncated to <= 63 chars by WinForms).
    pub tooltip: String,
    /// Disabled status line displaying active GPU / session counts.
    pub status_line: String,
    /// Disabled balance line displaying total Compute Unit balance.
    pub balance_line: String,
    /// Menu action label for restoring the main window.
    pub show_label: String,
    /// Menu action label for stopping all active VMs.
    pub stop_all_label: String,
    /// Menu action label for exiting the application.
    pub quit_label: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum TrayCommand {
    Update(TrayMenuSnapshot),
    Toast {
        title: String,
        body: String,
        level: ToastLevel,
    },
    Quit,
}

/// Persistent native System Tray & Windows Toast notification host.
pub struct TrayService {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    events_rx: Receiver<TrayEvent>,
    last_snapshot: Option<TrayMenuSnapshot>,
}

impl TrayService {
    /// Starts the native system tray host process on Windows, or creates a
    /// dormant no-op handle on non-Windows platforms.
    pub fn start(initial: TrayMenuSnapshot) -> Self {
        let (events_tx, events_rx) = mpsc::channel();

        #[cfg(windows)]
        {
            use std::io::{BufRead, BufReader};
            use std::os::windows::process::CommandExt;

            let mut cmd = Command::new("powershell.exe");
            if let Ok(exe_path) = std::env::current_exe() {
                cmd.env("COLAB_DASHBOARD_EXE", exe_path);
            }
            cmd.args([
                "-NoProfile",
                "-STA",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                WINDOWS_TRAY_HELPER_SCRIPT,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);

            match cmd.spawn() {
                Ok(mut child) => {
                    let stdin = child.stdin.take();
                    if let Some(stdout) = child.stdout.take() {
                        thread::Builder::new()
                            .name("colab-tray-reader".to_owned())
                            .spawn(move || {
                                let reader = BufReader::new(stdout);
                                for line in reader.lines().map_while(Result::ok) {
                                    let trimmed = line.trim();
                                    if trimmed.is_empty() {
                                        continue;
                                    }
                                    if let Ok(event) = serde_json::from_str::<TrayEvent>(trimmed)
                                        && events_tx.send(event).is_err()
                                    {
                                        break;
                                    }
                                }
                            })
                            .ok();
                    }

                    let mut service = Self {
                        child: Some(child),
                        stdin,
                        events_rx,
                        last_snapshot: None,
                    };
                    service.update_menu(initial);
                    return service;
                }
                Err(err) => {
                    warn!(%err, "Failed to start Windows system tray helper");
                }
            }
        }

        let _ = (events_tx, initial);
        Self {
            child: None,
            stdin: None,
            events_rx,
            last_snapshot: None,
        }
    }

    /// Updates the tray tooltip and context menu items if changed.
    pub fn update_menu(&mut self, snapshot: TrayMenuSnapshot) {
        if self.last_snapshot.as_ref() == Some(&snapshot) {
            return;
        }
        self.last_snapshot = Some(snapshot.clone());
        self.send_command(&TrayCommand::Update(snapshot));
    }

    /// Dispatches a native Windows Toast notification (with balloon fallback).
    pub fn send_toast(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        level: ToastLevel,
    ) {
        let cmd = TrayCommand::Toast {
            title: title.into(),
            body: body.into(),
            level,
        };
        self.send_command(&cmd);
    }

    /// Drains all pending user events emitted by the system tray without blocking.
    pub fn drain_events(&self) -> Vec<TrayEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.events_rx.try_recv() {
            out.push(ev);
        }
        out
    }

    fn send_command(&mut self, cmd: &TrayCommand) {
        let Some(stdin) = self.stdin.as_mut() else {
            return;
        };
        match serde_json::to_string(cmd) {
            Ok(encoded) => {
                if let Err(err) = writeln!(stdin, "{encoded}").and_then(|()| stdin.flush()) {
                    debug!(%err, "Tray helper stdin write failed; disabling tray channel");
                    self.stdin = None;
                }
            }
            Err(err) => {
                warn!(%err, "Failed to serialize tray command");
            }
        }
    }
}

impl Drop for TrayService {
    fn drop(&mut self) {
        self.send_command(&TrayCommand::Quit);
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            // Brief wait for WinForms NotifyIcon cleanup, then force-kill if stuck.
            for _ in 0..10 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                thread::sleep(std::time::Duration::from_millis(30));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// PowerShell STA host creating the native Windows NotifyIcon, context menu,
/// and WinRT Toast dispatcher with safe XML escaping and clean exit on EOF.
#[cfg(windows)]
const WINDOWS_TRAY_HELPER_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null

$icon = $null
if ($env:COLAB_DASHBOARD_EXE -and (Test-Path -LiteralPath $env:COLAB_DASHBOARD_EXE)) {
    $icon = [System.Drawing.Icon]::ExtractAssociatedIcon($env:COLAB_DASHBOARD_EXE)
}
if ($null -eq $icon) {
    $bmp = New-Object System.Drawing.Bitmap 32, 32
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.Clear([System.Drawing.Color]::Transparent)
    $bgBrush = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 245, 158, 11))
    $g.FillEllipse($bgBrush, 2, 2, 28, 28)
    $innerPen = New-Object System.Drawing.Pen ([System.Drawing.Color]::FromArgb(255, 24, 24, 27)), 3
    $g.DrawArc($innerPen, 7, 7, 18, 18, 35, 290)
    $g.Dispose()
    $icon = [System.Drawing.Icon]::FromHandle($bmp.GetHicon())
}

$menu = New-Object System.Windows.Forms.ContextMenuStrip
$statusItem = New-Object System.Windows.Forms.ToolStripMenuItem 'Colab Dashboard'
$statusItem.Enabled = $false
$balanceItem = New-Object System.Windows.Forms.ToolStripMenuItem 'Balance: 0.00 CCU'
$balanceItem.Enabled = $false
$sep1 = New-Object System.Windows.Forms.ToolStripSeparator
$showItem = New-Object System.Windows.Forms.ToolStripMenuItem 'Show Dashboard'
$stopAllItem = New-Object System.Windows.Forms.ToolStripMenuItem 'Stop All VMs'
$sep2 = New-Object System.Windows.Forms.ToolStripSeparator
$quitItem = New-Object System.Windows.Forms.ToolStripMenuItem 'Quit'

[void]$menu.Items.Add($statusItem)
[void]$menu.Items.Add($balanceItem)
[void]$menu.Items.Add($sep1)
[void]$menu.Items.Add($showItem)
[void]$menu.Items.Add($stopAllItem)
[void]$menu.Items.Add($sep2)
[void]$menu.Items.Add($quitItem)

$notify = New-Object System.Windows.Forms.NotifyIcon
$notify.Icon = $icon
$notify.Text = 'Colab Dashboard'
$notify.ContextMenuStrip = $menu
$notify.Visible = $true

function Emit-Event($name) {
    [Console]::Out.WriteLine('{"event":"' + $name + '"}')
    [Console]::Out.Flush()
}

$showItem.Add_Click({ Emit-Event 'restore' })
$stopAllItem.Add_Click({ Emit-Event 'stop_all' })
$quitItem.Add_Click({ Emit-Event 'quit' })
$notify.Add_DoubleClick({ Emit-Event 'restore' })

$queue = [System.Collections.Concurrent.ConcurrentQueue[string]]::new()
$eof = [ref]$false

$readerThread = [System.Threading.Thread]::new([System.Threading.ThreadStart]{
    while ($true) {
        $line = [Console]::In.ReadLine()
        if ($null -eq $line) {
            $queue.Enqueue('{"cmd":"quit"}')
            break
        }
        $queue.Enqueue($line)
    }
})
$readerThread.IsBackground = $true
$readerThread.Start()

function Show-Toast($title, $body, $level) {
    try {
        $safeTitle = [System.Security.SecurityElement]::Escape([string]$title)
        $safeBody = [System.Security.SecurityElement]::Escape([string]$body)
        $xmlStr = "<toast><visual><binding template='ToastGeneric'><text>$safeTitle</text><text>$safeBody</text></binding></visual></toast>"
        $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
        $xml.LoadXml($xmlStr)
        $toast = New-Object Windows.UI.Notifications.ToastNotification $xml
        $notifier = [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe')
        $notifier.Show($toast)
    } catch {
        $tipIcon = [System.Windows.Forms.ToolTipIcon]::Info
        if ($level -eq 'warning') { $tipIcon = [System.Windows.Forms.ToolTipIcon]::Warning }
        elseif ($level -eq 'error') { $tipIcon = [System.Windows.Forms.ToolTipIcon]::Error }
        $notify.ShowBalloonTip(5000, [string]$title, [string]$body, $tipIcon)
    }
}

$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 150
$timer.Add_Tick({
    $item = $null
    while ($queue.TryDequeue([ref]$item)) {
        try {
            $msg = $item | ConvertFrom-Json
            if ($msg.cmd -eq 'update') {
                $tip = [string]$msg.tooltip
                if ($tip.Length -gt 63) { $tip = $tip.Substring(0, 63) }
                $notify.Text = $tip
                $statusItem.Text = [string]$msg.status_line
                $balanceItem.Text = [string]$msg.balance_line
                $showItem.Text = [string]$msg.show_label
                $stopAllItem.Text = [string]$msg.stop_all_label
                $quitItem.Text = [string]$msg.quit_label
            } elseif ($msg.cmd -eq 'toast') {
                Show-Toast $msg.title $msg.body $msg.level
            } elseif ($msg.cmd -eq 'quit') {
                $timer.Stop()
                $notify.Visible = $false
                $notify.Dispose()
                $menu.Dispose()
                [System.Windows.Forms.Application]::ExitThread()
                return
            }
        } catch {}
    }
})
$timer.Start()
[System.Windows.Forms.Application]::Run()
"#;
