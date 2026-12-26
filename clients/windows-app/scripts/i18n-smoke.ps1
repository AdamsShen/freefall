param(
    [string]$Browser = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if (-not $Browser) {
    $Candidates = @(
        "$env:ProgramFiles\Google\Chrome\Application\chrome.exe",
        "${env:ProgramFiles(x86)}\Google\Chrome\Application\chrome.exe",
        "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe",
        "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
    )
    $Browser = $Candidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
}
if (-not $Browser -or -not (Test-Path -LiteralPath $Browser)) {
    throw "Chrome or Edge is required for the DOM smoke"
}

$Scratch = Join-Path ([IO.Path]::GetTempPath()) ("freefall-i18n-smoke-" + [guid]::NewGuid().ToString("N"))
$Profile = Join-Path $Scratch "profile"
$Site = Join-Path $Scratch "site"
New-Item -ItemType Directory -Force $Site, $Profile | Out-Null
foreach ($File in @("index.html", "styles.css", "app.js", "i18n-catalog.js", "i18n.js")) {
    Copy-Item -LiteralPath (Join-Path $Root "ui\$File") -Destination $Site
}

$Stub = @'
<script>
const smokeMode = new URLSearchParams(location.search).get("mode");
window.__i18nSmoke = {
  preferred: smokeMode === "system" ? ["fr-FR", "en-GB"] : ["zh-CN"],
  history: [{
    id: "smoke-task",
    title: "Illustrative task",
    titleRedacted: false,
    mode: "dry-run",
    state: "done",
    startedAtMs: Date.now(),
    durationMs: 2500,
    notes: ["Private note"],
    steps: [{
      text: "User-owned step",
      status: "done",
      ok: true,
      clocks: { see: 120, send: 240, think: 360, act: 480, app: 600, check: 720 },
      waitedMs: null
    }]
  }]
};
if (smokeMode === "system") localStorage.setItem("freefall-language", "system");
Object.defineProperty(window.navigator, "languages", {
  configurable: true,
  get: () => window.__i18nSmoke.preferred.slice()
});
Object.defineProperty(window.navigator, "language", {
  configurable: true,
  get: () => window.__i18nSmoke.preferred[0] || "zh-CN"
});
window.__TAURI__ = { event: { listen: async () => async () => {} } };
window.__TAURI_INTERNALS__ = {
  invoke: async (name) => {
    if (name === "history_list") return window.__i18nSmoke.history;
    if (name !== "get_snapshot") return undefined;
    return {
      protocolVersion: 1,
      revision: 1,
      trayReady: true,
      overlayReady: false,
      overlayBackend: "pending",
      webview2Version: "smoke",
      features: { liveDuplex: false, richOverlay: false, historyV2: true },
      live: { phase: "off", transcripts: [], generation: 1, provider: null, userActive: false, agentActive: false, error: null },
      speech: { enabled: false, engine: "system", rate: 0.5, status: "disabled", voices: [], openaiConfigured: false, error: null },
      teaching: { active: false, step: null, position: 0, total: 0 },
      audioStatus: null,
      connected: false,
      sessionError: null,
      historyWarning: null,
      modelSeesDrawings: false,
      hotkeyDown: false,
      hotkeyPresses: 0,
      consentRequired: false,
      consented: false,
      screenShared: false,
      phase: "denied",
      driveConsentRequired: false,
      driveConsented: false,
      pendingConfirm: null
    };
  }
};
</script>
'@

$Test = @'
<script>
setTimeout(() => {
  const mode = new URLSearchParams(location.search).get("mode");
  const task = document.getElementById("task-text");
  const select = document.getElementById("language-select");
  const readShell = () => ({
    lang: document.documentElement.lang,
    stored: localStorage.getItem("freefall-language"),
    pane: document.getElementById("pane-title").textContent,
    brand: document.querySelector(".brand .eyebrow").textContent,
    nav: document.querySelector('.nav-item[data-pane="home"] strong').textContent,
    tip: document.querySelector('.nav-item[data-pane="home"]').dataset.tip,
    consent: document.getElementById("consent").textContent,
    connection: document.getElementById("connection-hint").textContent,
    keys: document.getElementById("keys").textContent,
    speech: document.getElementById("speech-status").textContent,
    language: document.getElementById("language-resolved").textContent,
    toggle: document.getElementById("sidebar-toggle").getAttribute("aria-label"),
    toggleTitle: document.getElementById("sidebar-toggle").title,
    resizer: document.getElementById("sidebar-resizer").getAttribute("aria-label"),
    expand: document.querySelector(".details-expand").textContent,
    collapse: document.querySelector(".details-collapse").textContent,
    task: task.value
  });
  if (mode === "switch") {
    task.value = "Keep this task";
    select.value = "en-US";
    select.dispatchEvent(new Event("change"));
  }
  setTimeout(() => {
    const systemDetails = document.getElementById("system-details");
    const expandLabel = document.querySelector(".details-expand");
    const collapseLabel = document.querySelector(".details-collapse");
    systemDetails.open = false;
    const expandVisibleWhenClosed = getComputedStyle(expandLabel).display !== "none";
    systemDetails.open = true;
    const collapseVisibleWhenOpen = getComputedStyle(collapseLabel).display !== "none";
    const result = Object.assign(readShell(), {
      mode,
      expandVisibleWhenClosed,
      collapseVisibleWhenOpen,
      historyCount: document.getElementById("history-count").textContent,
      historyGroup: document.querySelector(".history-group")?.textContent,
      historyState: document.querySelector(".history-row-meta .state-dot")?.textContent,
      historyStepCount: document.querySelector(".history-row-meta span:nth-child(3)")?.textContent,
      historyReplay: document.querySelector(".detail-actions button")?.textContent,
      historyStepBody: document.querySelector(".history-step .step-heading strong")?.textContent,
      historyStepStatus: document.querySelector(".history-step .step-status")?.textContent,
      clockTooltip: document.querySelector(".clock-segment")?.title
    });
    if (mode === "system") {
      const before = readShell();
      Object.assign(result, {
        beforeLang: before.lang,
        beforeNav: before.nav,
        beforeToggle: before.toggle
      });
      window.__i18nSmoke.preferred = ["zh-CN"];
      window.dispatchEvent(new Event("languagechange"));
      Object.assign(result, {
        afterLang: document.documentElement.lang,
        afterNav: document.querySelector('.nav-item[data-pane="home"] strong').textContent,
        afterToggle: document.getElementById("sidebar-toggle").getAttribute("aria-label"),
        afterExpand: document.querySelector(".details-expand").textContent,
        afterHistoryGroup: document.querySelector(".history-group")?.textContent,
        afterHistoryStepStatus: document.querySelector(".history-step .step-status")?.textContent,
        afterClockTooltip: document.querySelector(".clock-segment")?.title,
        storedAfterSystemChange: localStorage.getItem("freefall-language")
      });
      select.value = "en-US";
      select.dispatchEvent(new Event("change"));
      window.__i18nSmoke.preferred = ["zh-CN"];
      window.dispatchEvent(new Event("languagechange"));
      Object.assign(result, {
        explicitLang: document.documentElement.lang,
        explicitNav: document.querySelector('.nav-item[data-pane="home"] strong').textContent,
        explicitStored: localStorage.getItem("freefall-language")
      });
    }
    const output = document.createElement("pre");
    output.id = "i18n-smoke-result";
    output.textContent = JSON.stringify(result);
    document.body.append(output);
  }, mode === "switch" ? 120 : 40);
}, 260);
</script>
'@

$IndexPath = Join-Path $Site "index.html"
$Html = Get-Content -Raw -LiteralPath $IndexPath
$Html = $Html.Replace(
    '<script src="i18n-catalog.js"></script>',
    "$Stub`n<script src=`"i18n-catalog.js`"></script>"
)
$Html = $Html.Replace(
    '<script src="app.js"></script>',
    "<script src=`"app.js`"></script>`n$Test"
)
Set-Content -LiteralPath $IndexPath -Value $Html -Encoding utf8

function Invoke-Page([string]$Mode) {
    $Url = "file:///$($IndexPath -replace '\\', '/')?mode=$Mode"
    $Arguments = @(
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--allow-file-access-from-files",
        "--user-data-dir=$Profile",
        "--virtual-time-budget=1800",
        "--dump-dom",
        $Url
    )
    $Stdout = Join-Path $Scratch "$Mode.html"
    $Stderr = Join-Path $Scratch "$Mode.stderr.log"
    $Process = Start-Process -FilePath $Browser -ArgumentList $Arguments -PassThru -Wait `
        -RedirectStandardOutput $Stdout -RedirectStandardError $Stderr
    $Rendered = Get-Content -Raw -LiteralPath $Stdout
    $Match = [regex]::Match($Rendered, '<pre id="i18n-smoke-result">(.*?)</pre>', "Singleline")
    if (-not $Match.Success) { throw "browser smoke did not produce a $Mode result" }
    return [System.Net.WebUtility]::HtmlDecode($Match.Groups[1].Value) | ConvertFrom-Json
}

try {
    $Switched = Invoke-Page "switch"
    $Expected = @{
        lang = "en-US"
        stored = "en-US"
        pane = "Home"
        brand = "Desktop voice assistant"
        nav = "Home"
        tip = "Home: consent, connection, and tasks"
        consent = "You chose not to share your screen. Freefall will not read it."
        connection = "Local service · Dry run mode"
        keys = "Hold to talk"
        speech = "Off"
        language = "Currently showing: English"
        toggle = "Collapse navigation to icons only"
        toggleTitle = "Collapse navigation to icons only"
        resizer = "Resize navigation sidebar"
        expand = "Expand"
        collapse = "Collapse"
        expandVisibleWhenClosed = $true
        collapseVisibleWhenOpen = $true
        historyCount = "Records: 1"
        historyGroup = "Today"
        historyState = "Completed"
        historyStepCount = "Steps: 1"
        historyReplay = "Replay in Dry run"
        historyStepBody = "User-owned step"
        historyStepStatus = "Done"
        clockTooltip = "Observe: 120 ms"
        task = "Keep this task"
    }
    foreach ($Pair in $Expected.GetEnumerator()) {
        if (-not $Switched.PSObject.Properties[$Pair.Key]) {
            throw "smoke result omitted $($Pair.Key): $($Switched | ConvertTo-Json -Compress)"
        }
        $Actual = $Switched.($Pair.Key)
        if ($Actual -ne $Pair.Value) {
            throw "$($Pair.Key) was '$Actual', expected '$($Pair.Value)'"
        }
    }

    $Restarted = Invoke-Page "restart"
    if ($Restarted.lang -ne "en-US" -or $Restarted.stored -ne "en-US") {
        throw "English selection did not survive restart"
    }
    if (
        $Restarted.nav -ne "Home" -or
        $Restarted.toggle -ne "Collapse navigation to icons only" -or
        $Restarted.historyGroup -ne "Today" -or
        $Restarted.historyState -ne "Completed"
    ) {
        throw "restored English navigation was incomplete"
    }

    $System = Invoke-Page "system"
    $SystemExpected = @{
        beforeLang = "en-US"
        beforeNav = "Home"
        beforeToggle = "Collapse navigation to icons only"
        afterLang = "zh-CN"
        afterNav = "主页"
        afterToggle = "收起导航栏，仅显示图标"
        afterExpand = "展开"
        afterHistoryGroup = "今天"
        afterHistoryStepStatus = "已完成"
        afterClockTooltip = "观察: 120 ms"
        storedAfterSystemChange = "system"
        explicitLang = "en-US"
        explicitNav = "Home"
        explicitStored = "en-US"
    }
    foreach ($Pair in $SystemExpected.GetEnumerator()) {
        if (-not $System.PSObject.Properties[$Pair.Key]) {
            throw "system smoke result omitted $($Pair.Key): $($System | ConvertTo-Json -Compress)"
        }
        $Actual = $System.($Pair.Key)
        if ($Actual -ne $Pair.Value) {
            throw "$($Pair.Key) was '$Actual', expected '$($Pair.Value)'"
        }
    }

    Write-Host "i18n DOM smoke passed: switch, history redraw, tooltip/aria, task preservation, restart persistence, system following"
} finally {
    $TempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
    $ResolvedScratch = [IO.Path]::GetFullPath($Scratch)
    if ($ResolvedScratch.StartsWith($TempRoot, [StringComparison]::OrdinalIgnoreCase)) {
        Remove-Item -LiteralPath $ResolvedScratch -Recurse -Force -ErrorAction SilentlyContinue
    }
}
