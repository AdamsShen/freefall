<#
.SYNOPSIS
  Stage the self-contained Python brain runtime for the Windows Tauri app.

.DESCRIPTION
  Creates <StageDir>\brain\python, matching the lookup rule in
  clients\windows-app\src\brain_service.rs for an executable at
  <InstallDir>\bin\freefall-windows-app.exe:

    <InstallDir>\brain\python\python.exe

  The runtime is python.org's Windows embeddable Python, pinned by version
  and SHA-256. All executable files from that archive must have a valid
  Authenticode signature from their exact expected signer (Python Software
  Foundation, or Microsoft for the Visual C++ runtime DLLs). Dependencies
  come from scripts\brain-lock-windows.txt with hashes, wheels only, and the
  brain itself is built offline from this checkout.

  The embeddable Python has no pip, so -HostPython must be a full Python of
  the same major.minor version. -PythonArchive may point at the already
  verified archive for a repeatable build without another download.

  This script only stages files. It does not build or sign the MSI.
#>
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)] [string] $StageDir,
  [string] $WorkDir = "",
  [ValidatePattern('^3\.\d+\.\d+$')] [string] $PythonVersion = "3.13.17",
  [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $PythonSha256 = "9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38",
  [string] $HostPython = "python",
  [string] $PythonArchive = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$OnWindows = (-not (Test-Path variable:IsWindows)) -or $IsWindows
if (-not $OnWindows) { throw "the Windows brain runtime can only be staged on Windows" }

$Here = $PSScriptRoot
$Root = (Resolve-Path -LiteralPath (Join-Path $Here "..\..\..")).Path
$StageDir = [IO.Path]::GetFullPath($StageDir)
if (-not $WorkDir) { $WorkDir = Join-Path (Split-Path -Parent $StageDir) "brain-work" }
$WorkDir = [IO.Path]::GetFullPath($WorkDir)
$BrainDir = [IO.Path]::GetFullPath((Join-Path $StageDir "brain"))
$PyDir = Join-Path $BrainDir "python"

if (-not $BrainDir.StartsWith($StageDir.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
  throw "refusing to clear a brain directory outside $StageDir"
}
if (Test-Path -LiteralPath $BrainDir) { Remove-Item -LiteralPath $BrainDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path $BrainDir, $WorkDir | Out-Null

Write-Host "1/4 python.org embeddable Python $PythonVersion, checked and signed"
$PythonUrl = "https://www.python.org/ftp/python/$PythonVersion/python-$PythonVersion-embed-amd64.zip"
$SuppliedArchive = [bool] $PythonArchive
if ($SuppliedArchive) {
  $Archive = (Resolve-Path -LiteralPath $PythonArchive).Path
} else {
  $Archive = Join-Path $WorkDir "python-$PythonVersion-embed-amd64.zip"
  if (-not (Test-Path -LiteralPath $Archive)) {
    $Partial = "$Archive.part"
    try {
      Invoke-WebRequest -Uri $PythonUrl -OutFile $Partial -UseBasicParsing
      Move-Item -LiteralPath $Partial -Destination $Archive -Force
    } finally {
      if (Test-Path -LiteralPath $Partial) { Remove-Item -LiteralPath $Partial -Force }
    }
  }
}
$Actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Archive).Hash
if ($Actual -ne $PythonSha256.ToUpperInvariant()) {
  if (-not $SuppliedArchive) { Remove-Item -LiteralPath $Archive -Force }
  throw "Python archive SHA-256 is $Actual, expected $PythonSha256"
}
Expand-Archive -LiteralPath $Archive -DestinationPath $PyDir
$Python = Join-Path $PyDir "python.exe"
if (-not (Test-Path -LiteralPath $Python)) {
  throw "the archive has no python.exe (use the embed-amd64 zip)"
}

function Get-FullDir([string] $Path) {
  [IO.Path]::GetFullPath($Path).Replace('/', '\').TrimEnd('\')
}
$PyDirFull = Get-FullDir $PyDir

# Smart App Control runs signed or reputable code only. Every executable
# file python.org ships must have a valid signature from an exact expected
# signer, matched by certificate thumbprint and common name.
$PsfName = "Python Software Foundation"
$PsfThumbprints = @(
  "BC3C0F36FC89EE2CAB2F6A91C724C8C0DB625032",
  "D168B1A7474EF0190D23B7CABEB4482986ED73F6",
  "36168EE17C1A240517388540C903BB6717DD2563"
)
$MsSigners = @{
  "2650247AC56048BC7928663C02733D25898A1D6E" = "Microsoft Windows Software Compatibility Publisher"
  "AD714D3C4B2B794A95441375C954130E9109EF4C" = "Microsoft Windows"
  "667BBA1E1F478221AA65DE4F75187A751B03A453" = "Microsoft Windows"
}
$MsFiles = @("vcruntime140.dll", "vcruntime140_1.dll")
$PeFilter = { $_.Extension -in @(".exe", ".dll", ".pyd") }
$SimpleName = [System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName
$PyBinaries = @(Get-ChildItem -LiteralPath $PyDir -Recurse -File | Where-Object $PeFilter)
if ($PyBinaries.Count -lt 10) {
  throw "too few binaries in the embeddable Python ($($PyBinaries.Count))"
}
$Unexpected = @()
foreach ($File in $PyBinaries) {
  $Signature = Get-AuthenticodeSignature -LiteralPath $File.FullName
  $Certificate = $Signature.SignerCertificate
  $CommonName = if ($Certificate) { $Certificate.GetNameInfo($SimpleName, $false) } else { "" }
  $Thumbprint = if ($Certificate) { $Certificate.Thumbprint.ToUpperInvariant() } else { "" }
  if ($MsFiles -ccontains $File.Name -and (Get-FullDir $File.DirectoryName) -eq $PyDirFull) {
    $Ok = $Signature.Status -eq "Valid" -and $MsSigners.ContainsKey($Thumbprint) -and $CommonName -ceq $MsSigners[$Thumbprint]
  } else {
    $Ok = $Signature.Status -eq "Valid" -and $CommonName -ceq $PsfName -and $PsfThumbprints -ccontains $Thumbprint
  }
  if (-not $Ok) {
    $Unexpected += "$($File.Name): status $($Signature.Status), signer '$CommonName', thumbprint $Thumbprint"
  }
}
if ($Unexpected.Count -gt 0) {
  foreach ($Line in $Unexpected) { Write-Host "unexpected signature: $Line" }
  throw "$($Unexpected.Count) file(s) in the embeddable Python have an unexpected signature"
}

# The ._pth file is the complete sys.path of an embeddable Python; env vars
# and the registry are ignored. Keep site-packages and process .pth files.
$Pth = @(Get-ChildItem -LiteralPath $PyDir -Filter "python*._pth")
if ($Pth.Count -ne 1) {
  throw "expected one python*._pth file, found $($Pth.Count)"
}
$StdlibZip = $Pth[0].BaseName + ".zip"
Set-Content -LiteralPath $Pth[0].FullName -Encoding ascii -Value @($StdlibZip, ".", "Lib\site-packages", "import site")
$SitePackages = Join-Path $PyDir "Lib\site-packages"
New-Item -ItemType Directory -Force -Path $SitePackages | Out-Null

Write-Host "2/4 brain and its hash-locked dependencies (wheels only)"
$Want = ($PythonVersion -split '\.')[0..1] -join '.'
$HostMinor = (& $HostPython -I -c "import sys; print('%d.%d' % sys.version_info[:2])").Trim()
if ($LASTEXITCODE -ne 0) { throw "cannot run the host Python '$HostPython'" }
if ($HostMinor -ne $Want) {
  throw "the host Python is $HostMinor; it must be $Want, like the embeddable Python"
}

$Lock = Join-Path $Root "scripts\brain-lock-windows.txt"
$LockTool = Join-Path $Root "scripts\dmg_brain.py"
$SavedPip = @{}
$PipNames = @("PIP_CONFIG_FILE", "PIP_NO_INPUT") +
  @(Get-ChildItem env: | Where-Object { $_.Name -like "PIP_*" } | ForEach-Object { $_.Name })
foreach ($Name in ($PipNames | Select-Object -Unique)) {
  $SavedPip[$Name] = [Environment]::GetEnvironmentVariable($Name, "Process")
  [Environment]::SetEnvironmentVariable($Name, $null, "Process")
}

$BuildVenv = [IO.Path]::GetFullPath((Join-Path $WorkDir "build-venv"))
if (-not $BuildVenv.StartsWith($WorkDir.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
  throw "refusing to clear a build venv outside $WorkDir"
}
try {
  $env:PIP_CONFIG_FILE = "nul"
  $env:PIP_NO_INPUT = "1"
  & $HostPython -I $LockTool check-lock --target windows
  if ($LASTEXITCODE -ne 0) {
    throw "scripts\brain-lock-windows.txt does not match pyproject.toml"
  }

  if (Test-Path -LiteralPath $BuildVenv) { Remove-Item -LiteralPath $BuildVenv -Recurse -Force }
  & $HostPython -I -m venv $BuildVenv
  if ($LASTEXITCODE -ne 0) { throw "cannot create the build venv" }
  $Pip = Join-Path $BuildVenv "Scripts\python.exe"
  $Common = @(
    "-I", "-m", "pip", "install", "--disable-pip-version-check", "--no-cache-dir", "--no-compile",
    "--no-warn-script-location", "--no-deps"
  )
  $Locked = @(
    "--require-hashes", "--only-binary", ":all:", "--index-url", "https://pypi.org/simple", "-r", $Lock
  )
  & $Pip @Common @Locked
  if ($LASTEXITCODE -ne 0) {
    throw "pip could not install the locked wheels into the build venv"
  }
  & $Pip -I -m pip check
  if ($LASTEXITCODE -ne 0) {
    throw "the locked wheels do not satisfy each other's requirements"
  }

  $Report = Join-Path $WorkDir "pip-report.json"
  & $Pip @Common @Locked --target $SitePackages --report $Report
  if ($LASTEXITCODE -ne 0) { throw "pip could not install the locked wheels" }
  & $HostPython -I $LockTool check-report --target windows --report $Report
  if ($LASTEXITCODE -ne 0) { throw "pip installed something that is not an exact pin" }
  & $Pip @Common --target $SitePackages --no-build-isolation --no-index $Root
  if ($LASTEXITCODE -ne 0) { throw "pip install of the brain failed" }
} finally {
  foreach ($Name in $SavedPip.Keys) {
    [Environment]::SetEnvironmentVariable($Name, $SavedPip[$Name], "Process")
  }
  if (Test-Path -LiteralPath $BuildVenv) { Remove-Item -LiteralPath $BuildVenv -Recurse -Force }
}

Write-Host "3/4 prune, compile and verify the staged brain"
$Pruned = [Collections.Generic.List[string]]::new()
function Remove-StagePath([string] $Relative) {
  $Target = Join-Path $SitePackages $Relative
  if (Test-Path -LiteralPath $Target) {
    $Item = Get-Item -LiteralPath $Target
    Remove-Item -LiteralPath $Item.FullName -Recurse -Force
    $Pruned.Add($Relative)
  }
}
foreach ($Relative in @(
  "setuptools", "_distutils_hack", "distutils-precedence.pth",
  "adodbapi", "isapi", "pythonwin", "win32com", "win32comext", "pythoncom.py",
  "win32\Demos", "win32\test", "win32\scripts", "win32\include", "win32\libs"
)) {
  Remove-StagePath $Relative
}
foreach ($Item in @(Get-ChildItem -LiteralPath $SitePackages -Filter "setuptools-*.dist-info" -Force -ErrorAction SilentlyContinue)) {
  Remove-Item -LiteralPath $Item.FullName -Recurse -Force
  $Pruned.Add($Item.Name)
}
$Win32Keep = @("win32api.pyd", "win32job.pyd", "_win32sysloader.pyd")
$Win32Dir = Join-Path $SitePackages "win32"
if (-not (Test-Path -LiteralPath (Join-Path $Win32Dir "win32api.pyd"))) {
  throw "pywin32's win32\win32api.pyd is missing: its layout changed"
}
foreach ($Item in @(Get-ChildItem -LiteralPath $Win32Dir -File | Where-Object $PeFilter | Where-Object { $Win32Keep -notcontains $_.Name })) {
  Remove-Item -LiteralPath $Item.FullName -Force
  $Pruned.Add($Item.Name)
}
foreach ($Item in @(Get-ChildItem -LiteralPath (Join-Path $SitePackages "pywin32_system32") -File -Filter "pythoncom*.dll" -ErrorAction SilentlyContinue)) {
  Remove-Item -LiteralPath $Item.FullName -Force
  $Pruned.Add($Item.Name)
}
if (-not ($Pruned.Contains("setuptools") -and $Pruned.Contains("pythonwin"))) {
  throw "setuptools or pywin32's pythonwin was not found to leave out: check the prune list"
}
Write-Host "left out ($($Pruned.Count)): $($Pruned -join ', ')"

foreach ($Scripts in @((Join-Path $SitePackages "bin"), (Join-Path $PyDir "Scripts"))) {
  if (Test-Path -LiteralPath $Scripts) { Remove-Item -LiteralPath $Scripts -Recurse -Force }
}
Get-ChildItem -LiteralPath $SitePackages -Recurse -Filter "direct_url.json" | Remove-Item -Force
Get-ChildItem -LiteralPath $PyDir -Recurse -Directory -Filter "__pycache__" | Remove-Item -Recurse -Force
& $Python -I -B -m compileall -f -q -j 0 --invalidation-mode unchecked-hash -s $PyDir -p "brain\python" (Join-Path $PyDir "Lib")
if ($LASTEXITCODE -ne 0) { throw "compileall failed" }

$ImportCheck = "import freefall, freefall.cli, pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities, onnxruntime, onnx_asr, numpy; print('brain runtime ok')"
& $Python -I -B -c $ImportCheck
if ($LASTEXITCODE -ne 0) { throw "the staged brain does not import" }

$Needles = @($Root, $StageDir, $PyDir, $WorkDir) |
  ForEach-Object { $_.TrimEnd('\'); $_.Replace('\', '/') } |
  Where-Object { $_ } |
  Select-Object -Unique
$Hits = @(Get-ChildItem -LiteralPath $PyDir -Recurse -File | Select-String -SimpleMatch -Pattern $Needles -List)
if ($Hits) {
  $Hits | ForEach-Object { Write-Host "build path in: $($_.Path)" }
  throw "build-machine paths left in the staged brain runtime"
}

Write-Host "4/4 manifest"
$Files = @(Get-ChildItem -LiteralPath $PyDir -Recurse -File)
$Manifest = [ordered]@{
  python_version = $PythonVersion
  python_archive_sha256 = $Actual.ToLowerInvariant()
  lock_sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $Lock).Hash.ToLowerInvariant()
  file_count = $Files.Count
  bytes = [int64] ($Files | Measure-Object -Property Length -Sum).Sum
}
$ManifestPath = Join-Path $WorkDir "brain-stage-manifest.json"
$Encoding = New-Object System.Text.UTF8Encoding($false)
[IO.File]::WriteAllText($ManifestPath, ($Manifest | ConvertTo-Json -Depth 4), $Encoding)
Write-Host "staged $($Manifest.file_count) files ($($Manifest.bytes) bytes) at $PyDir"
Write-Host "manifest $ManifestPath"
