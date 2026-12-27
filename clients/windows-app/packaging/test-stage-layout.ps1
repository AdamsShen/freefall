<#
.SYNOPSIS
  Offline layout and isolated-import check for the staged Windows app.

.DESCRIPTION
  Verifies the install tree produced by build-poc-msi.ps1 without network
  access:

    <install>\bin\freefall-windows-app.exe
    <install>\brain\python\python.exe
    <install>\brain\python\python313._pth
    <install>\brain\python\Lib\site-packages\*

  It applies the same exe.parent().parent() lookup used by
  clients\windows-app\src\brain_service.rs, copies the tree to a temporary
  path containing spaces, points PYTHONPATH/PYTHONHOME/PYTHONUSERBASE at a
  decoy and removes the repository from PATH. The copied brain must still
  import freefall and the pywin32 modules used by mcp under -I -B.
#>
param(
  [Parameter(Mandatory = $true)] [string] $Stage,
  [switch] $SkipClient
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$OnWindows = (-not (Test-Path variable:IsWindows)) -or $IsWindows
if (-not $OnWindows) { throw "the staged Windows app layout can only be checked on Windows" }

$StageRoot = (Resolve-Path -LiteralPath $Stage).Path.TrimEnd('\')
$StageApp = Join-Path $StageRoot "bin\freefall-windows-app.exe"
$StagedPython = Join-Path $StageRoot "brain\python\python.exe"
if (-not $SkipClient -and -not (Test-Path -LiteralPath $StageApp)) {
  throw "missing staged client: $StageApp"
}
if (-not (Test-Path -LiteralPath $StagedPython)) {
  throw "missing staged brain Python: $StagedPython"
}

# Same derivation as brain_service.rs: bundled_python takes the executable's
# parent's parent as the install root and looks for brain\python there.
$DerivedInstall = Split-Path -Parent (Split-Path -Parent $StageApp)
$DerivedPython = Join-Path $DerivedInstall "brain\python\python.exe"
if ($DerivedPython -ne $StagedPython) {
  throw "brain_service lookup resolves '$DerivedPython', expected '$StagedPython'"
}

$PthFiles = @(Get-ChildItem -LiteralPath (Split-Path -Parent $StagedPython) -Filter "python*._pth")
if ($PthFiles.Count -ne 1) { throw "expected one python*._pth, found $($PthFiles.Count)" }
$PthLines = @(Get-Content -LiteralPath $PthFiles[0].FullName | Where-Object { $_.Trim() })
$ExpectedPth = @("$($PthFiles[0].BaseName).zip", ".", "Lib\site-packages", "import site")
if (($PthLines -join "|") -ne ($ExpectedPth -join "|")) {
  throw "unexpected ._pth contents: $($PthLines -join ', ')"
}
$Site = Join-Path $StageRoot "brain\python\Lib\site-packages"
foreach ($Relative in @(
  "freefall\__init__.py", "freefall\cli.py", "mcp\__init__.py",
  "win32\win32api.pyd", "win32\win32job.pyd", "win32\_win32sysloader.pyd",
  "pywin32_system32"
)) {
  if (-not (Test-Path -LiteralPath (Join-Path $Site $Relative))) {
    throw "missing from site-packages: $Relative"
  }
}
foreach ($Pruned in @(
  "setuptools", "_distutils_hack", "distutils-precedence.pth", "pythonwin",
  "win32comext", "adodbapi", "isapi"
)) {
  if (Test-Path -LiteralPath (Join-Path $Site $Pruned)) {
    throw "pruned package still staged: $Pruned"
  }
}
if (@(Get-ChildItem -LiteralPath $Site -Recurse -Filter "direct_url.json" -ErrorAction SilentlyContinue).Count -gt 0) {
  throw "direct_url.json reveals the build checkout"
}

$TempBase = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
$TempRoot = Join-Path $TempBase ("freefall layout " + [Guid]::NewGuid().ToString("N"))
if (-not $TempRoot.StartsWith($TempBase + '\', [StringComparison]::OrdinalIgnoreCase)) {
  throw "temporary layout path escaped the temp directory: $TempRoot"
}
$InstallCopy = Join-Path $TempRoot "Freefall"
$Decoy = Join-Path $TempRoot "decoy"
$SavedEnv = @{}
$EnvNames = @("PATH", "PYTHONPATH", "PYTHONHOME", "PYTHONUSERBASE")

try {
  New-Item -ItemType Directory -Force -Path $TempRoot, $Decoy | Out-Null
  Copy-Item -LiteralPath $StageRoot -Destination $InstallCopy -Recurse -Force
  [IO.File]::WriteAllText(
    (Join-Path $Decoy "freefall.py"),
    "raise RuntimeError('decoy freefall imported')\r\n",
    [Text.Encoding]::ASCII
  )

  $CopyApp = Join-Path $InstallCopy "bin\freefall-windows-app.exe"
  $CopyPython = Join-Path (Join-Path $InstallCopy "brain") "python\python.exe"
  $CopyDerivedInstall = Split-Path -Parent (Split-Path -Parent $CopyApp)
  if ((Join-Path $CopyDerivedInstall "brain\python\python.exe") -ne $CopyPython) {
    throw "relocated tree does not match the brain_service lookup"
  }

  foreach ($Name in $EnvNames) {
    $SavedEnv[$Name] = [Environment]::GetEnvironmentVariable($Name, "Process")
  }
  $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
  $env:PYTHONPATH = $Decoy
  $env:PYTHONHOME = $Decoy
  $env:PYTHONUSERBASE = $Decoy

  $ImportCode = @'
import pathlib
import sys
import freefall
import freefall.cli
import pywintypes
import win32api
import win32con
import win32job
import mcp.os.win32.utilities

assert sys.flags.isolated == 1
assert sys.flags.dont_write_bytecode == 1
site = pathlib.Path(sys.executable).resolve().parent / "Lib" / "site-packages"
loaded = pathlib.Path(freefall.__file__).resolve()
assert site in loaded.parents, loaded
decoy = pathlib.Path(sys.argv[1]).resolve()
for entry in sys.path:
    if entry and pathlib.Path(entry).resolve().is_relative_to(decoy):
        raise AssertionError("decoy is on sys.path: " + entry)
print("INSTALLED_BRAIN_IMPORTS_OK")
'@

  Push-Location -LiteralPath $InstallCopy
  try {
    $ImportOutput = & $CopyPython -I -B -c $ImportCode $Decoy 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0 -or $ImportOutput -notmatch "INSTALLED_BRAIN_IMPORTS_OK") {
      throw "relocated brain imports failed:`n$ImportOutput"
    }
    $HelpOutput = & $CopyPython -I -B -m freefall.cli serve --help 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0 -or $HelpOutput -notmatch "(?i)usage") {
      throw "relocated brain CLI --help failed:`n$HelpOutput"
    }
  } finally {
    Pop-Location
  }
} finally {
  foreach ($Name in $EnvNames) {
    if ($SavedEnv.ContainsKey($Name)) {
      [Environment]::SetEnvironmentVariable($Name, $SavedEnv[$Name], "Process")
    }
  }
  if (Test-Path -LiteralPath $TempRoot) {
    $ResolvedTempRoot = [IO.Path]::GetFullPath($TempRoot)
    if (-not $ResolvedTempRoot.StartsWith($TempBase + '\', [StringComparison]::OrdinalIgnoreCase)) {
      throw "refusing to remove a temporary path outside the temp directory: $ResolvedTempRoot"
    }
    Remove-Item -LiteralPath $ResolvedTempRoot -Recurse -Force
  }
}

Write-Host "layout ok: $StageRoot"
Write-Host "brain_service lookup ok: bin\freefall-windows-app.exe -> ..\brain\python\python.exe"
Write-Host "isolated relocated imports ok: freefall.cli, pywintypes, win32api, win32con, win32job, mcp"
