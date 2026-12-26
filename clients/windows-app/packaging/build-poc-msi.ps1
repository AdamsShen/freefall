param(
    [string]$Wix = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Here = $PSScriptRoot
$Root = (Resolve-Path (Join-Path $Here "..")).Path
$Repo = (Resolve-Path (Join-Path $Root "..\..")).Path
$Out = Join-Path $Root "target\poc-msi"
$Stage = Join-Path $Out "stage"
$Cache = Join-Path $Repo ".scratch"
$Bootstrapper = Join-Path $Cache "MicrosoftEdgeWebView2Setup.exe"
$Url = "https://go.microsoft.com/fwlink/p/?LinkId=2124703"

if (-not $Wix) {
    $Wix = Join-Path $Repo "clients\windows\packaging\out\tools\wix-5.0.2\wix.exe"
}
if (-not (Test-Path -LiteralPath $Wix)) {
    throw "WiX 5 was not found at $Wix; pass -Wix with an existing wix.exe"
}

New-Item -ItemType Directory -Force $Out, $Stage, $Cache | Out-Null
if (-not (Test-Path -LiteralPath $Bootstrapper)) {
    Invoke-WebRequest -Uri $Url -OutFile $Bootstrapper -UseBasicParsing
}
$Signature = Get-AuthenticodeSignature -LiteralPath $Bootstrapper
if ($Signature.Status -ne "Valid" -or $Signature.SignerCertificate.Subject -notmatch "CN=Microsoft Corporation") {
    throw "WebView2 bootstrapper is not validly signed by Microsoft"
}

Push-Location -LiteralPath $Root
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "release build failed" }
} finally {
    Pop-Location
}

Copy-Item -LiteralPath (Join-Path $Root "target\release\freefall-windows-app.exe") -Destination $Stage -Force
Copy-Item -LiteralPath $Bootstrapper -Destination $Stage -Force
$Msi = Join-Path $Out "Freefall.msi"
& $Wix build (Join-Path $Here "FreefallTauriPoc.wxs") -arch x64 -d "StageDir=$Stage" -o $Msi
if ($LASTEXITCODE -ne 0) { throw "MSI build failed" }

$Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Msi).Hash
Write-Host "built $Msi"
Write-Host "sha256 $Hash"
Write-Host "bootstrapper sha256 $((Get-FileHash -Algorithm SHA256 -LiteralPath $Bootstrapper).Hash)"
