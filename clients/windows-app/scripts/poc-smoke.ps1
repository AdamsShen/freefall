param(
    [string]$Binary = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Here = $PSScriptRoot
$Root = (Resolve-Path (Join-Path $Here "..")).Path
$Repo = (Resolve-Path (Join-Path $Root "..\..")).Path
$Scratch = Join-Path $Repo ".scratch"
$Logs = Join-Path $Root "target\poc-smoke"
if (-not $Binary) {
    $Binary = Join-Path $Root "target\debug\freefall-windows-app.exe"
}
New-Item -ItemType Directory -Force $Logs | Out-Null

Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class FreefallPocWindows {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")]
    static extern bool EnumWindows(EnumProc callback, IntPtr lParam);
    [DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")]
    static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int count);

    public static int VisibleMain(uint pid) {
        int count = 0;
        EnumWindows((hwnd, _) => {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner != pid || !IsWindowVisible(hwnd)) return true;
            var title = new StringBuilder(256);
            GetWindowText(hwnd, title, title.Capacity);
            if (title.ToString() == "Freefall") count++;
            return true;
        }, IntPtr.Zero);
        return count;
    }
}

public static class FreefallPocKeys {
    [StructLayout(LayoutKind.Sequential)]
    struct MouseInput { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Sequential)]
    struct KeyboardInput { public ushort key, scan; public uint flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Explicit)]
    struct InputUnion { [FieldOffset(0)] public MouseInput mouse; [FieldOffset(0)] public KeyboardInput keyboard; }
    [StructLayout(LayoutKind.Sequential)]
    struct Input { public uint type; public InputUnion value; }
    [DllImport("user32.dll", SetLastError = true)]
    static extern uint SendInput(uint count, Input[] inputs, int size);
    [DllImport("user32.dll")]
    static extern short GetAsyncKeyState(int key);

    static void Send(ushort key, uint flags) {
        var inputs = new Input[1];
        inputs[0].type = 1;
        inputs[0].value.keyboard.key = key;
        inputs[0].value.keyboard.flags = flags;
        if (SendInput(1, inputs, Marshal.SizeOf(typeof(Input))) != 1) {
            throw new Exception("SendInput failed: " + Marshal.GetLastWin32Error());
        }
    }

    public static void HoldToTalk() {
        Send(0x11, 0);
        Send(0x10, 0);
        Send(0x20, 0);
        System.Threading.Thread.Sleep(80);
        if ((GetAsyncKeyState(0xA2) & 0x8000) == 0 ||
            (GetAsyncKeyState(0xA0) & 0x8000) == 0 ||
            (GetAsyncKeyState(0x20) & 0x8000) == 0) {
            throw new Exception("synthetic hold-to-talk state was not observable");
        }
        System.Threading.Thread.Sleep(140);
        Send(0x20, 2);
        Send(0x10, 2);
        Send(0x11, 2);
    }
}
'@

function Assert-Log([string]$Text, [string[]]$Events) {
    foreach ($Event in $Events) {
        if ($Text -notmatch "(?m)\t$([regex]::Escape($Event))\t") {
            throw "missing diagnostic event: $Event"
        }
    }
}

function Wait-Log([string]$Path, [string]$Pattern, [int]$Seconds, $Process) {
    $Deadline = (Get-Date).AddSeconds($Seconds)
    do {
        Start-Sleep -Milliseconds 100
        $Text = if (Test-Path -LiteralPath $Path) { Get-Content -Raw -LiteralPath $Path } else { "" }
        if ($Text -match $Pattern) { return $Text }
        if ($Process.HasExited) { throw "process exited before $Pattern`n$Text" }
    } while ((Get-Date) -lt $Deadline)
    throw "timed out waiting for $Pattern`n$Text"
}

Write-Host "1/4 disabled rich overlay startup"
$PreviousFeatures = [Environment]::GetEnvironmentVariable("FREEFALL_FEATURES", "Process")
Remove-Item Env:FREEFALL_FEATURES -ErrorAction SilentlyContinue
$DisabledLog = Join-Path $Logs "feature-disabled.log"
Remove-Item -LiteralPath $DisabledLog -ErrorAction SilentlyContinue
$env:FREEFALL_POC_LOG = $DisabledLog
$Disabled = Start-Process -FilePath $Binary -ArgumentList "--hidden-probe" -PassThru
if (-not $Disabled.WaitForExit(8000)) {
    $Disabled.Kill()
    throw "feature-disabled hidden probe did not exit"
}
if ($Disabled.ExitCode -ne 0) { throw "feature-disabled hidden probe exited $($Disabled.ExitCode)" }
$Text = Get-Content -Raw -LiteralPath $DisabledLog
Assert-Log $Text @("overlay_disabled", "tray_ready", "hotkey_worker_started", "hidden_probe_complete")
if ($Text -match "(?m)\toverlay_ready\t") {
    throw "rich_overlay was disabled but the native overlay still started"
}
Write-Host "   pass: rich_overlay can be disabled without creating the native overlay"

Write-Host "2/4 hidden tray startup"
$env:FREEFALL_FEATURES = "live_duplex,rich_overlay,history_v2"
$HiddenLog = Join-Path $Logs "hidden.log"
Remove-Item -LiteralPath $HiddenLog -ErrorAction SilentlyContinue
$env:FREEFALL_POC_LOG = $HiddenLog
$env:FREEFALL_OVERLAY_DUMP = "1"
$Hidden = Start-Process -FilePath $Binary -ArgumentList "--hidden-probe" -PassThru
Start-Sleep -Milliseconds 900
$Visible = [FreefallPocWindows]::VisibleMain([uint32]$Hidden.Id)
if ($Hidden.HasExited) { throw "hidden process exited during startup" }
if ($Visible -ne 0) { throw "hidden startup created $Visible visible main window(s)" }
if (-not $Hidden.WaitForExit(8000)) {
    $Hidden.Kill()
    throw "hidden probe did not exit"
}
if ($Hidden.ExitCode -ne 0) { throw "hidden probe exited $($Hidden.ExitCode)" }
$Text = Get-Content -Raw -LiteralPath $HiddenLog
Assert-Log $Text @("tray_ready", "overlay_ready", "hotkey_worker_started", "startup_hidden", "hidden_probe_complete")
if ($Text -match "(?m)\twindow_created\t") { throw "hidden startup created the WebView window" }
Write-Host "   pass: tray + overlay + hotkey worker, no visible main window"

Write-Host "3/4 IPC, consent and hidden-window hotkey"
$SelfLog = Join-Path $Logs "selftest.log"
Remove-Item -LiteralPath $SelfLog -ErrorAction SilentlyContinue
$env:FREEFALL_POC_LOG = $SelfLog
$env:FREEFALL_FEATURES = "live_duplex,rich_overlay,history_v2"
$Self = Start-Process -FilePath $Binary -ArgumentList "--self-test" -PassThru
$null = Wait-Log $SelfLog "consent_approved" 12 $Self
[FreefallPocKeys]::HoldToTalk()
if (-not $Self.WaitForExit(12000)) {
    $Self.Kill()
    throw "self-test timed out"
}
$env:FREEFALL_FEATURES = $PreviousFeatures
$Text = Get-Content -Raw -LiteralPath $SelfLog
Assert-Log $Text @(
    "tray_ready",
    "overlay_ready",
    "window_created",
    "poc_check_passed",
    "consent_requested",
    "consent_approved",
    "hotkey_down",
    "hotkey_up",
    "poc_finish"
)
foreach ($Check in @("i18n_switch", "overlay_actions", "history_ipc", "event_bridge", "consent_gate_before_approval", "consent_gate_after_approval", "hotkey_background_capture", "self_test")) {
    if ($Text -notmatch [regex]::Escape($Check)) { throw "missing diagnostic check: $Check" }
}
if ($Self.ExitCode -ne 0) { throw "self-test exited $($Self.ExitCode)`n$Text" }
$Overlay = Get-Content -Raw -LiteralPath (Join-Path $env:TEMP "freefall-overlay-state.txt")
if (($Overlay -split "`r?`n")[0] -ne "poc") { throw "native overlay did not receive the poc state" }
Write-Host "   pass: real WebView IPC, explicit consent gate, hotkey down/up"

Write-Host "4/4 WebView2 runtime detection"
$Version = (Select-String -LiteralPath $SelfLog -Pattern "`twebview2_detected`t([^`r`n]+)" | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $Version -or $Version -eq "missing") { throw "WebView2 runtime was not detected" }
Write-Host "   pass: WebView2 $Version"
Write-Host "POC smoke test passed"
