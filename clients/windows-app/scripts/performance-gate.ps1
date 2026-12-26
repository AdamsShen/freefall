param(
    [string]$Binary = "",
    [int]$IdleSeconds = 10
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Here = $PSScriptRoot
$Root = (Resolve-Path (Join-Path $Here "..")).Path
if (-not $Binary) {
    $Binary = Join-Path $Root "target\debug\freefall-windows-app.exe"
}
if (-not (Test-Path -LiteralPath $Binary)) {
    throw "freefall-windows-app.exe was not found; run cargo build first"
}
if ($IdleSeconds -lt 5) {
    throw "IdleSeconds must be at least 5"
}

function Read-EventTime {
    param([string]$Log, [string]$Pattern)
    $match = Select-String -LiteralPath $Log -Pattern $Pattern | Select-Object -First 1
    if (-not $match) {
        throw "log event did not arrive: $Pattern"
    }
    $fields = $match.Line -split "`t", 3
    return [double]$fields[0]
}

function Read-ProcessSample {
    param([int]$ProcessId)
    $process = Get-Process -Id $ProcessId
    return [ordered]@{
        privateBytes = [int64]$process.PrivateMemorySize64
        handles = [int]$process.HandleCount
        threads = [int]$process.Threads.Count
        cpuSeconds = [double]$process.CPU
    }
}

$Output = Join-Path $Root "target\performance-gate"
New-Item -ItemType Directory -Force $Output | Out-Null
$Log = Join-Path $Output "show.log"
Remove-Item -LiteralPath $Log -ErrorAction SilentlyContinue
$env:FREEFALL_POC_LOG = $Log
$env:FREEFALL_FEATURES = "live_duplex,rich_overlay,history_v2"

$Process = Start-Process -FilePath $Binary -ArgumentList "--show" -PassThru
try {
    $Deadline = (Get-Date).AddSeconds(20)
    do {
        if ($Process.HasExited) {
            throw "Freefall exited before the UI became ready (exit $($Process.ExitCode))"
        }
        $Ready = (Test-Path -LiteralPath $Log) -and
            (Select-String -LiteralPath $Log -Pattern "`tpoc_check_passed`tui_ready:" -Quiet)
        if (-not $Ready) {
            Start-Sleep -Milliseconds 100
        }
    } while (-not $Ready -and (Get-Date) -lt $Deadline)
    if (-not $Ready) {
        throw "timed out waiting for the WebView UI-ready event"
    }

    $Started = Read-EventTime $Log "`tcontroller_start`t"
    $Overlay = (Read-EventTime $Log "`toverlay_ready`t") - $Started
    $Tray = (Read-EventTime $Log "`ttray_ready`t") - $Started
    $Hotkey = (Read-EventTime $Log "`thotkey_worker_started`t") - $Started
    $Window = (Read-EventTime $Log "`twindow_created`t") - $Started
    $UiReady = (Read-EventTime $Log "`tpoc_check_passed`tui_ready:") - $Started

    Start-Sleep -Seconds 2
    $Before = Read-ProcessSample $Process.Id
    Start-Sleep -Seconds $IdleSeconds
    $After = Read-ProcessSample $Process.Id

    $Result = [ordered]@{
        capturedAt = (Get-Date).ToString("o")
        windowsBuild = [Environment]::OSVersion.Version.ToString()
        idleSeconds = $IdleSeconds
        startupMs = [ordered]@{
            overlayReady = [int64]$Overlay
            trayReady = [int64]$Tray
            hotkeyWorker = [int64]$Hotkey
            firstWindow = [int64]$Window
            webViewReady = [int64]$UiReady
        }
        idle = [ordered]@{
            privateBytesBefore = $Before.privateBytes
            privateBytesAfter = $After.privateBytes
            privateBytesGrowth = $After.privateBytes - $Before.privateBytes
            handlesBefore = $Before.handles
            handlesAfter = $After.handles
            handlesGrowth = $After.handles - $Before.handles
            threadsBefore = $Before.threads
            threadsAfter = $After.threads
            threadsGrowth = $After.threads - $Before.threads
            cpuSeconds = [Math]::Round($After.cpuSeconds - $Before.cpuSeconds, 3)
        }
    }
    $Result | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $Output "summary.json")
    $Result | ConvertTo-Json -Depth 5

    $Failures = @()
    if ($Overlay -gt 5000) { $Failures += "overlay startup exceeded 5000 ms" }
    if ($Tray -gt 5000) { $Failures += "tray startup exceeded 5000 ms" }
    if ($Hotkey -gt 5000) { $Failures += "hotkey worker exceeded 5000 ms" }
    if ($Window -gt 5000) { $Failures += "first window exceeded 5000 ms" }
    if ($UiReady -gt 8000) { $Failures += "WebView UI readiness exceeded 8000 ms" }
    if ($Result.idle.privateBytesGrowth -gt 16MB) { $Failures += "private memory grew over 16 MiB while idle" }
    if ($Result.idle.handlesGrowth -gt 16) { $Failures += "handle count grew over 16 while idle" }
    if ($Result.idle.threadsGrowth -gt 4) { $Failures += "thread count grew over 4 while idle" }
    if ($Result.idle.cpuSeconds -gt 1.0) { $Failures += "idle CPU exceeded 1.0 second during the sample" }
    if ($Failures.Count) {
        throw ($Failures -join "; ")
    }
    Write-Host "performance gate passed"
} finally {
    if (-not $Process.HasExited) {
        Stop-Process -Id $Process.Id -Force
    }
}
