<#
.SYNOPSIS
  Build the Windows Tauri app MSI with a self-contained Python brain runtime.

.DESCRIPTION
  1. Build the release freefall-windows-app.exe (unless -ClientExe is given).
  2. Stage it at stage\bin\freefall-windows-app.exe and the bundled brain at
     stage\brain\python\ (python.org embeddable Python, hash-locked
     dependencies, the brain built offline from this checkout).
  3. Run the offline layout/import check against the staged tree.
  4. Build target\poc-msi\Freefall.msi with the Microsoft WebView2
     bootstrapper embedded as a binary.

  The installed tree is:

    %LOCALAPPDATA%\Freefall\bin\freefall-windows-app.exe
    %LOCALAPPDATA%\Freefall\brain\python\python.exe

  With the executable in bin\, brain_service.rs derives the install root as
  exe.parent().parent() and finds brain\python\python.exe without PATH
  Python, the repository .venv, or user environment variables.

.EXAMPLE
  pwsh clients/windows-app/packaging/build-poc-msi.ps1 -HostPython python
#>
param(
  [string] $Wix = "",
  [string] $WixVersion = "5.0.2",
  [string] $Version = "0.1.0",
  [ValidatePattern('^3\.\d+\.\d+$')] [string] $PythonVersion = "3.13.17",
  [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $PythonSha256 = "9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38",
  [string] $HostPython = "python",
  [string] $PythonArchive = "",
  [string] $ClientExe = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$OnWindows = (-not (Test-Path variable:IsWindows)) -or $IsWindows
if (-not $OnWindows) { throw "the Windows MSI can only be built on Windows" }

$Here = $PSScriptRoot
$Root = (Resolve-Path -LiteralPath (Join-Path $Here "..")).Path
$Repo = (Resolve-Path -LiteralPath (Join-Path $Root "..\..")).Path
$Out = [IO.Path]::GetFullPath((Join-Path $Root "target\poc-msi"))
$Stage = [IO.Path]::GetFullPath((Join-Path $Out "stage"))
$BrainWork = Join-Path $Out "brain-work"
$Cache = Join-Path $Repo ".scratch"
$Bootstrapper = Join-Path $Cache "MicrosoftEdgeWebView2Setup.exe"
$Url = "https://go.microsoft.com/fwlink/p/?LinkId=2124703"

if (-not $Wix) {
  $Candidates = @(
    (Join-Path $Out "tools\wix-$WixVersion\wix.exe"),
    (Join-Path $Repo "clients\windows\packaging\out\tools\wix-$WixVersion\wix.exe")
  )
  foreach ($Candidate in $Candidates) {
    if (Test-Path -LiteralPath $Candidate) {
      $Wix = $Candidate
      break
    }
  }
}
if (-not $Wix) {
  if (-not (Get-Command dotnet -ErrorAction SilentlyContinue)) {
    throw "WiX $WixVersion needs the .NET 8 runtime (dotnet was not found); install .NET or pass -Wix"
  }
  $Tools = Join-Path $Out "tools\wix-$WixVersion"
  if (-not (Test-Path -LiteralPath (Join-Path $Tools "wix.exe"))) {
    dotnet tool install --tool-path $Tools wix --version $WixVersion
    if ($LASTEXITCODE -ne 0) { throw "cannot install WiX $WixVersion" }
  }
  $Wix = Join-Path $Tools "wix.exe"
}
$Wix = (Resolve-Path -LiteralPath $Wix).Path

New-Item -ItemType Directory -Force -Path $Out, $Cache | Out-Null
if (-not $Stage.StartsWith($Out.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
  throw "refusing to clear a stage directory outside $Out"
}
if (Test-Path -LiteralPath $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $Stage "bin") | Out-Null

Write-Host "1/4 client (release)"
if ($ClientExe) {
  $BuiltClient = (Resolve-Path -LiteralPath $ClientExe).Path
} else {
  Push-Location -LiteralPath $Root
  try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "release build failed" }
  } finally {
    Pop-Location
  }
  $BuiltClient = Join-Path $Root "target\release\freefall-windows-app.exe"
}
$StagedClient = Join-Path $Stage "bin\freefall-windows-app.exe"
Copy-Item -LiteralPath $BuiltClient -Destination $StagedClient -Force
& $HostPython -I (Join-Path $Repo "scripts\ci\check_msi.py") imports $StagedClient
if ($LASTEXITCODE -ne 0) {
  throw "the client needs a Visual C++ runtime DLL; a clean Windows cannot be assumed to have it"
}

Write-Host "2/4 bundled Python brain runtime"
& (Join-Path $Here "stage-brain-runtime.ps1") `
  -StageDir $Stage `
  -WorkDir $BrainWork `
  -PythonVersion $PythonVersion `
  -PythonSha256 $PythonSha256 `
  -HostPython $HostPython `
  -PythonArchive $PythonArchive

Write-Host "3/4 offline layout and isolated import check"
& (Join-Path $Here "test-stage-layout.ps1") -Stage $Stage

Write-Host "4/4 WebView2 bootstrapper and MSI (WiX $WixVersion)"
if (-not (Test-Path -LiteralPath $Bootstrapper)) {
  Invoke-WebRequest -Uri $Url -OutFile $Bootstrapper -UseBasicParsing
}
$Signature = Get-AuthenticodeSignature -LiteralPath $Bootstrapper
if ($Signature.Status -ne "Valid" -or $Signature.SignerCertificate.Subject -notmatch "CN=Microsoft Corporation") {
  throw "WebView2 bootstrapper is not validly signed by Microsoft"
}

$Msi = Join-Path $Out "Freefall.msi"
Push-Location -LiteralPath $Out
try {
  & $Wix build (Join-Path $Here "FreefallTauriPoc.wxs") -arch x64 `
    -d "Version=$Version" `
    -d "StageDir=$Stage" `
    -d "Bootstrapper=$Bootstrapper" `
    -o $Msi
  if ($LASTEXITCODE -ne 0) { throw "WiX build failed" }
} finally {
  Pop-Location
}

$Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Msi).Hash
$BrainManifest = Join-Path $BrainWork "brain-stage-manifest.json"
Write-Host "built $Msi"
Write-Host "sha256 $Hash"
Write-Host "bootstrapper sha256 $((Get-FileHash -Algorithm SHA256 -LiteralPath $Bootstrapper).Hash)"
if (Test-Path -LiteralPath $BrainManifest) { Write-Host "brain manifest $BrainManifest" }
