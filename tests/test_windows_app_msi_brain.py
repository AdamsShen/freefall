"""Static and layout checks for the Windows Tauri MSI's bundled brain runtime.

The Tauri app used to install only freefall-windows-app.exe. It now installs
the app at bin\\freefall-windows-app.exe and a self-contained Python brain at
brain\\python\\python.exe, matching brain_service.rs's
exe.parent().parent() + brain\\python\\python.exe lookup.

These tests are offline and do not need .NET, WiX or a downloaded wheel. The
real MSI build and isolated-import check run in build-poc-msi.ps1 and
test-stage-layout.ps1 on Windows.
"""

import re
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PKG = ROOT / "clients/windows-app/packaging"
WXS_TEXT = (PKG / "FreefallTauriPoc.wxs").read_text(encoding="utf-8")
BUILD = (PKG / "build-poc-msi.ps1").read_text(encoding="utf-8")
STAGE = (PKG / "stage-brain-runtime.ps1").read_text(encoding="utf-8")
LAYOUT = (PKG / "test-stage-layout.ps1").read_text(encoding="utf-8")
BRAIN_SERVICE = (ROOT / "clients/windows-app/src/brain_service.rs").read_text(encoding="utf-8")
OLD_MSI = (ROOT / "clients/windows/packaging/build-msi.ps1").read_text(encoding="utf-8")
W = "{http://wixtoolset.org/schemas/v4/wxs}"


def wxs() -> ET.Element:
    return ET.fromstring(WXS_TEXT)


def default(text: str, param: str) -> str:
    m = re.search(rf"\$({param}) = \"([^\"]+)\"", text)
    assert m, f"no default for -{param}"
    return m.group(2)


def test_msi_installs_the_app_and_brain_tree_under_localappdata():
    pkg = wxs().find(f"{W}Package")
    assert pkg.get("Scope") == "perUser"
    assert pkg.get("Version") == "$(var.Version)"
    standard = [d for d in pkg.findall(f"{W}StandardDirectory") if d.get("Id") == "LocalAppDataFolder"]
    assert len(standard) == 1
    install = standard[0].find(f"{W}Directory")
    assert install.get("Id") == "INSTALLFOLDER" and install.get("Name") == "Freefall"

    group = [g for g in pkg.findall(f"{W}ComponentGroup") if g.get("Id") == "Staged"]
    assert len(group) == 1 and group[0].get("Directory") == "INSTALLFOLDER"
    files = group[0].find(f"{W}Files")
    assert files is not None and files.get("Include") == "$(var.StageDir)\\**"
    feature = pkg.find(f"{W}Feature")
    assert feature.find(f"{W}ComponentGroupRef").get("Id") == "Staged"

    # The test client must not be installed at the install root: brain_service
    # takes exe.parent().parent() as the install root.
    assert 'Source="$(var.StageDir)\\freefall-windows-app.exe"' not in WXS_TEXT
    binary = pkg.find(f"{W}Binary")
    assert binary is not None and binary.get("SourceFile") == "$(var.Bootstrapper)"


def test_staged_layout_is_bin_and_brain_python():
    assert "let install = exe.parent()?.parent()?;" in BRAIN_SERVICE
    assert 'install.join("brain").join("python").join(python_executable_name())' in BRAIN_SERVICE
    assert 'Join-Path $Stage "bin\\freefall-windows-app.exe"' in BUILD
    assert '$BrainDir = [IO.Path]::GetFullPath((Join-Path $StageDir "brain"))' in STAGE
    assert '$PyDir = Join-Path $BrainDir "python"' in STAGE


def test_brain_conventional_layout_resolves_from_installed_executable(tmp_path):
    """Offline simulation of the brain_service path calculation."""
    install = tmp_path / "Freefall"
    exe = install / "bin/freefall-windows-app.exe"
    python = install / "brain/python/python.exe"
    exe.parent.mkdir(parents=True)
    python.parent.mkdir(parents=True)
    exe.write_bytes(b"MZ")
    python.write_bytes(b"MZ")

    resolved = exe.parent.parent / "brain/python/python.exe"
    assert resolved == python
    # The repository .venv is intentionally absent from this fake clean install.
    assert not (install / ".venv").exists()


def test_build_script_stages_client_and_runtime_then_builds_pinned_msi():
    assert "target\\poc-msi" in BUILD
    assert "Freefall.msi" in BUILD
    assert "cargo build --release --locked" in BUILD
    assert 'Join-Path $Here "stage-brain-runtime.ps1"' in BUILD
    assert "-StageDir $Stage" in BUILD
    assert "-WorkDir $BrainWork" in BUILD
    assert "-PythonVersion $PythonVersion" in BUILD
    assert "-PythonSha256 $PythonSha256" in BUILD
    assert "-HostPython $HostPython" in BUILD
    assert "-PythonArchive $PythonArchive" in BUILD
    assert 'Join-Path $Here "test-stage-layout.ps1") -Stage $Stage' in BUILD
    assert '"Version=$Version"' in BUILD and '"StageDir=$Stage"' in BUILD
    assert '"Bootstrapper=$Bootstrapper"' in BUILD
    assert 'Get-AuthenticodeSignature -LiteralPath $Bootstrapper' in BUILD
    assert 'Status -ne "Valid"' in BUILD
    assert "check_msi.py\") imports $StagedClient" in BUILD


def test_embedded_python_pin_matches_the_existing_windows_msi():
    # The CLI MSI already proved this python.org embeddable runtime survives
    # Smart App Control. Keep the two Windows MSIs on the same pin.
    for name in ("PythonVersion", "PythonSha256"):
        assert default(STAGE, name) == default(OLD_MSI, name), name
    assert "9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38" in STAGE
    assert "https://www.python.org/ftp/python/$PythonVersion/python-$PythonVersion-embed-amd64.zip" in STAGE
    assert "Get-FileHash -Algorithm SHA256" in STAGE
    assert "Expand-Archive -LiteralPath $Archive" in STAGE
    assert "brain-standalone" not in STAGE and "install_only" not in STAGE


def test_embedded_python_signatures_are_exact_signer_and_thumbprint_checks():
    assert "Get-AuthenticodeSignature" in STAGE
    assert '$PsfName = "Python Software Foundation"' in STAGE
    assert '$MsFiles = @("vcruntime140.dll", "vcruntime140_1.dll")' in STAGE
    assert '$Signature.Status -eq "Valid"' in STAGE
    assert "$CommonName -ceq $PsfName -and $PsfThumbprints -ccontains $Thumbprint" in STAGE
    assert "$MsSigners.ContainsKey($Thumbprint) -and $CommonName -ceq $MsSigners[$Thumbprint]" in STAGE
    assert len(re.findall(r'"([0-9A-F]{40})"', STAGE)) == 6


def test_dependencies_are_hash_locked_from_windows_lock_without_machine_pip_config():
    assert "$Lock = Join-Path $Root \"scripts\\brain-lock-windows.txt\"" in STAGE
    assert "check-lock --target windows" in STAGE
    assert 'Name -like "PIP_*"' in STAGE and '$env:PIP_CONFIG_FILE = "nul"' in STAGE
    assert '"--require-hashes", "--only-binary", ":all:", "--index-url", "https://pypi.org/simple", "-r", $Lock' in STAGE
    assert '"--no-deps"' in STAGE
    assert "--no-build-isolation --no-index $Root" in STAGE
    assert "check-report --target windows --report $Report" in STAGE
    assert '"Lib\\site-packages", "import site"' in STAGE
    assert "$HostMinor -ne $Want" in STAGE


def test_stage_prunes_compiles_relocatably_and_proves_imports():
    for pruned in ('"setuptools"', '"_distutils_hack"', '"pythonwin"', '"win32comext"'):
        assert pruned in STAGE
    assert '$Win32Keep = @("win32api.pyd", "win32job.pyd", "_win32sysloader.pyd")' in STAGE
    assert "freefall, freefall.cli, pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities" in STAGE
    assert "--invalidation-mode unchecked-hash -s $PyDir -p \"brain\\python\"" in STAGE
    assert 'Filter "direct_url.json"' in STAGE
    assert "build-machine paths left in the staged brain runtime" in STAGE
    assert "$Python -I -B -m compileall" in STAGE and "& $Python -I -B -c $ImportCheck" in STAGE


def test_offline_layout_check_uses_isolated_relocated_runtime_and_decoys():
    assert '[string] $PythonArchive = ""' in STAGE
    assert "Resolve-Path -LiteralPath $PythonArchive" in STAGE
    assert "Split-Path -Parent (Split-Path -Parent $StageApp)" in LAYOUT
    assert 'Join-Path $DerivedInstall "brain\\python\\python.exe"' in LAYOUT
    assert '$PthFiles[0].BaseName' in LAYOUT
    assert '$ExpectedPth = @("$($PthFiles[0].BaseName).zip", ".", "Lib\\site-packages", "import site")' in LAYOUT
    assert '$env:PYTHONPATH = $Decoy' in LAYOUT
    assert '$env:PYTHONHOME = $Decoy' in LAYOUT
    assert '$env:PYTHONUSERBASE = $Decoy' in LAYOUT
    assert '$env:PATH = "$env:SystemRoot\\System32;$env:SystemRoot"' in LAYOUT
    assert "& $CopyPython -I -B -c $ImportCode $Decoy" in LAYOUT
    assert "& $CopyPython -I -B -m freefall.cli serve --help" in LAYOUT
    assert "freefall.cli" in LAYOUT and "mcp.os.win32.utilities" in LAYOUT
    assert "Invoke-WebRequest" not in LAYOUT
    assert "relocated tree does not match the brain_service lookup" in LAYOUT
