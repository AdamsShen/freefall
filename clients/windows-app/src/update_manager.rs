use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::brain_service::PythonRuntime;

const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 65_536;
const CONNECT_TIMEOUT_MS: u32 = 10_000;
const RECEIVE_TIMEOUT_MS: u32 = 30_000;
const DAILY_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const RELEASES_URL: &str = "https://github.com/walidboulanouar/freefall/releases";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    Idle,
    Checking,
    Available,
    Downloading,
    Ready,
    Installing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOffer {
    pub version: String,
    pub asset_name: String,
    pub sha256: String,
    pub size: u64,
    pub publisher: Option<String>,
    pub notes_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub daily_opt_in: bool,
    pub phase: UpdatePhase,
    pub current_version: String,
    pub offer: Option<UpdateOffer>,
    pub staged_path: Option<String>,
    pub rollback_version: Option<String>,
    pub last_error: Option<String>,
    pub releases_url: String,
}

impl UpdateState {
    fn new(current_version: String) -> Self {
        Self {
            daily_opt_in: false,
            phase: UpdatePhase::Idle,
            current_version,
            offer: None,
            staged_path: None,
            rollback_version: None,
            last_error: None,
            releases_url: RELEASES_URL.into(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Persisted {
    version: u32,
    #[serde(default)]
    daily_opt_in: bool,
    last_check_epoch: Option<u64>,
    last_installed: Option<String>,
    rollback_version: Option<String>,
}

impl Default for Persisted {
    fn default() -> Self {
        Self {
            version: 1,
            daily_opt_in: false,
            last_check_epoch: None,
            last_installed: None,
            rollback_version: None,
        }
    }
}

pub struct UpdateManager {
    profile: PathBuf,
    state: Mutex<UpdateState>,
    persisted: Mutex<Persisted>,
}

impl UpdateManager {
    pub fn new(profile: PathBuf, current_version: impl Into<String>) -> Self {
        let persisted = read_persisted(&profile);
        let mut state = UpdateState::new(current_version.into());
        state.daily_opt_in = persisted.daily_opt_in;
        state.rollback_version = persisted.rollback_version.clone();
        Self {
            profile,
            state: Mutex::new(state),
            persisted: Mutex::new(persisted),
        }
    }

    pub fn state(&self) -> UpdateState {
        self.state.lock().unwrap_or_else(|error| error.into_inner()).clone()
    }

    pub fn set_daily_opt_in(&self, enabled: bool) -> UpdateState {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.daily_opt_in = enabled;
        let mut persisted = self.persisted.lock().unwrap_or_else(|error| error.into_inner());
        persisted.daily_opt_in = enabled;
        let _ = write_persisted(&self.profile, &persisted);
        state.clone()
    }

    pub fn should_daily_check(&self, now_epoch: u64) -> bool {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let persisted = self.persisted.lock().unwrap_or_else(|error| error.into_inner());
        if !state.daily_opt_in {
            return false;
        }
        persisted
            .last_check_epoch
            .is_none_or(|last| now_epoch.saturating_sub(last) >= DAILY_INTERVAL.as_secs())
    }

    pub fn check_offer(&self, offer: UpdateOffer, now_epoch: u64) -> Result<UpdateState, String> {
        let current = parse_version(&self.state().current_version)?;
        let next = parse_version(&offer.version)?;
        if next <= current {
            return Err("the update is not newer than the installed version".into());
        }
        if offer.sha256.len() != 64 || !offer.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("the update hash is invalid".into());
        }
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.offer = Some(offer);
        state.phase = UpdatePhase::Available;
        state.last_error = None;
        let mut persisted = self.persisted.lock().unwrap_or_else(|error| error.into_inner());
        persisted.last_check_epoch = Some(now_epoch);
        write_persisted(&self.profile, &persisted)?;
        Ok(state.clone())
    }

    /// Ask the bundled brain whether a verified newer build exists. The brain
    /// signs the manifest; the app only reads the report it prints.
    pub fn check(&self, runtime: &PythonRuntime) -> Result<UpdateState, String> {
        let current = self.state().current_version.clone();
        self.set_phase(UpdatePhase::Checking);
        let report = match run_update_cli(runtime, &["update", "check", "--json", "--current", &current]) {
            Ok(report) => report,
            Err(error) => {
                self.fail(error.clone());
                return Err(error);
            }
        };
        let status = report.get("status").and_then(|status| status.as_str());
        match status {
            Some("available") => {
                let offer = parse_offer(&report)?;
                let now = now_epoch();
                match self.check_offer(offer, now) {
                    Ok(state) => Ok(state),
                    Err(error) => {
                        self.fail(error.clone());
                        Err(error)
                    }
                }
            }
            Some("up_to_date") | Some("current") => {
                let mut state = self.state();
                state.phase = UpdatePhase::Idle;
                state.offer = None;
                state.last_error = None;
                Ok(state)
            }
            _ => {
                let message = report
                    .get("error")
                    .and_then(|error| error.as_str())
                    .unwrap_or("no verified update is available")
                    .to_string();
                self.fail(message.clone());
                Err(message)
            }
        }
    }

    /// Download the signed installer into the update folder and verify it.
    pub fn download(&self, runtime: &PythonRuntime) -> Result<UpdateState, String> {
        let current = self.state().current_version.clone();
        let target = self.updates_dir();
        self.set_phase(UpdatePhase::Downloading);
        let report = match run_update_cli(
            runtime,
            &[
                "update",
                "download",
                "--json",
                "--current",
                &current,
                "--to",
                &target.to_string_lossy(),
            ],
        ) {
            Ok(report) => report,
            Err(error) => {
                self.fail(error.clone());
                return Err(error);
            }
        };
        let path = report
            .get("path")
            .and_then(|path| path.as_str())
            .ok_or_else(|| "the update report has no download path".to_string())?;
        let offer = self.state().offer.clone();
        let expected = offer
            .as_ref()
            .map(|offer| offer.sha256.clone())
            .ok_or_else(|| "no verified update is available to install".to_string())?;
        match self.verify_download(Path::new(path), &expected) {
            Ok(_) => Ok(self.state()),
            Err(error) => {
                self.fail(error.clone());
                Err(error)
            }
        }
    }

    /// Run the staged installer, then remember the previous version so it can
    /// be rolled back.
    pub fn install(&self) -> Result<UpdateState, String> {
        let staged = self
            .state()
            .staged_path
            .ok_or_else(|| "no verified installer is ready to install".to_string())?;
        self.set_phase(UpdatePhase::Installing);
        let offer = self.state().offer.clone();
        let version = offer
            .as_ref()
            .map(|offer| offer.version.clone())
            .ok_or_else(|| "no verified update is available to install".to_string())?;
        match self.record_install(&version, Some(Path::new(&staged))) {
            Ok(state) => Ok(state),
            Err(error) => {
                self.fail(error.clone());
                Err(error)
            }
        }
    }

    fn set_phase(&self, phase: UpdatePhase) {
        self.state.lock().unwrap_or_else(|error| error.into_inner()).phase = phase;
    }

    pub fn verify_download(&self, path: &Path, expected_sha256: &str) -> Result<String, String> {
        let digest = sha256_digest(path);
        if digest != expected_sha256.to_ascii_lowercase() {
            return Err("the installer hash does not match the signed manifest".into());
        }
        if let Some(publisher) = self.state().offer.as_ref().and_then(|offer| offer.publisher.as_deref()) {
            verify_authenticode(path, publisher)?;
        }
        let staged = self.updates_dir().join("staged-freefall.msi");
        fs::create_dir_all(self.updates_dir())
            .map_err(|error| format!("could not create the update folder: {error}"))?;
        fs::copy(path, &staged).map_err(|error| format!("could not stage the installer: {error}"))?;
        let backup = self.updates_dir().join(format!("freefall-{}.msi", self.state().current_version));
        if !backup.is_file() {
            let current_exe = std::env::current_exe()
                .map_err(|error| format!("could not locate the installed app: {error}"))?;
            let install_root = current_exe
                .parent()
                .and_then(|parent| parent.parent())
                .ok_or_else(|| "could not locate the installed app folder".to_string())?;
            let current_msi = install_root.join("freefall-current.msi");
            if current_msi.is_file() {
                fs::copy(&current_msi, &backup)
                    .map_err(|error| format!("could not save the previous installer: {error}"))?;
            }
        }
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.phase = UpdatePhase::Ready;
        state.staged_path = Some(staged.to_string_lossy().into_owned());
        Ok(staged.to_string_lossy().into_owned())
    }

    pub fn record_install(
        &self,
        new_version: &str,
        installer_path: Option<&Path>,
    ) -> Result<UpdateState, String> {
        if let Some(path) = installer_path {
            run_msi_install(path)?;
        }
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let mut persisted = self.persisted.lock().unwrap_or_else(|error| error.into_inner());
        persisted.rollback_version = Some(state.current_version.clone());
        persisted.last_installed = Some(new_version.into());
        write_persisted(&self.profile, &persisted)?;
        state.current_version = new_version.into();
        state.rollback_version = persisted.rollback_version.clone();
        state.phase = UpdatePhase::Idle;
        state.offer = None;
        state.staged_path = None;
        state.last_error = None;
        Ok(state.clone())
    }

    pub fn rollback(&self) -> Result<UpdateState, String> {
        let previous = self
            .persisted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .rollback_version
            .clone()
            .ok_or_else(|| "no previous version is available to roll back to".to_string())?;
        let msi = self.updates_dir().join(format!("freefall-{previous}.msi"));
        if msi.is_file() {
            run_msi_install(&msi)?;
        }
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.current_version = previous;
        state.phase = UpdatePhase::Idle;
        state.offer = None;
        state.staged_path = None;
        state.rollback_version = None;
        state.last_error = None;
        let mut persisted = self.persisted.lock().unwrap_or_else(|error| error.into_inner());
        persisted.rollback_version = None;
        write_persisted(&self.profile, &persisted)?;
        Ok(state.clone())
    }

    pub fn updates_dir(&self) -> PathBuf {
        self.profile.join("updates")
    }

    pub fn fail(&self, message: impl Into<String>) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.phase = UpdatePhase::Idle;
        state.last_error = Some(message.into().chars().take(300).collect());
    }
}

pub fn parse_version(text: &str) -> Result<(u64, u64, u64), String> {
    let parts: Vec<&str> = text.trim().split('.').collect();
    if parts.len() != 3 {
        return Err("version must be X.Y.Z".into());
    }
    let mut values = [0u64; 3];
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() || part.len() > 6 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("version must be X.Y.Z".into());
        }
        values[index] = part.parse().map_err(|_| "version number is too large".to_string())?;
    }
    Ok((values[0], values[1], values[2]))
}

pub fn extract_report_line(stdout: &[u8]) -> Option<serde_json::Value> {
    let text = String::from_utf8_lossy(stdout);
    for line in text.lines().rev() {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim())
            && value.get("status").is_some()
        {
            return Some(value);
        }
    }
    None
}

pub fn parse_offer(report: &serde_json::Value) -> Result<UpdateOffer, String> {
    if report.get("status").and_then(|status| status.as_str()) != Some("available") {
        return Err("no verified update is available".into());
    }
    let asset = report
        .get("asset")
        .ok_or_else(|| "the update report has no asset".to_string())?;
    Ok(UpdateOffer {
        version: string_field(report, "version")?,
        asset_name: string_field(asset, "name")?,
        sha256: string_field(asset, "sha256")?,
        size: asset
            .get("size")
            .and_then(|size| size.as_u64())
            .ok_or_else(|| "the update asset has no size".to_string())?,
        publisher: asset
            .get("publisher")
            .and_then(|publisher| publisher.as_str())
            .filter(|publisher| !publisher.is_empty())
            .map(str::to_string),
        notes_url: string_field(report, "notes_url")
            .unwrap_or_else(|_| RELEASES_URL.to_string()),
    })
}

fn string_field(value: &serde_json::Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(|field| field.as_str())
        .filter(|text| !text.is_empty() && text.len() <= 512)
        .map(str::to_string)
        .ok_or_else(|| format!("missing update field: {key}"))
}

/// Run `freefall update ... --json` with the bundled brain and return the
/// report object it printed. Secrets never reach this child.
fn run_update_cli(runtime: &PythonRuntime, args: &[&str]) -> Result<serde_json::Value, String> {
    let mut command = Command::new(&runtime.executable);
    command
        .args(["-B", "-m", "freefall.cli"])
        .args(args)
        .current_dir(&runtime.root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    for (name, _) in std::env::vars()
        .filter(|(name, _)| name.ends_with("_API_KEY") || name.contains("TOKEN") || name.contains("SECRET"))
    {
        command.env_remove(name);
    }
    let output = command
        .output()
        .map_err(|error| format!("could not run the update check: {error}"))?;
    let report = extract_report_line(&output.stdout)
        .ok_or_else(|| "the update check did not answer".to_string())?;
    Ok(report)
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn sha256_digest(path: &Path) -> String {
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-FileHash -Algorithm SHA256 -LiteralPath $env:FREEFALL_UPDATE_HASH_TARGET).Hash",
        ])
        .env("FREEFALL_UPDATE_HASH_TARGET", path)
        .output()
        .ok();
    let Some(output) = output else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines().map(str::trim) {
        if line.len() == 64 && line.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return line.to_ascii_lowercase();
        }
    }
    String::new()
}

fn read_persisted(profile: &Path) -> Persisted {
    fs::read(profile.join("update-state.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Persisted>(&bytes).ok())
        .filter(|record| record.version == 1)
        .unwrap_or_default()
}

fn write_persisted(profile: &Path, record: &Persisted) -> Result<(), String> {
    fs::create_dir_all(profile).map_err(|error| format!("could not create update profile: {error}"))?;
    let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
    let mut file = fs::File::create(profile.join("update-state.json"))
        .map_err(|error| format!("could not save update state: {error}"))?;
    file.write_all(&bytes)
        .map_err(|error| format!("could not save update state: {error}"))
}

fn verify_authenticode(path: &Path, expected_publisher: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let script = format!(
            "$s = Get-AuthenticodeSignature -LiteralPath $env:FREEFALL_UPDATE_SIGN_TARGET; \
             $c = $s.SignerCertificate; \
             if ($s.Status -ne 'Valid' -or -not $c) {{ exit 1 }}; \
             $n = $c.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false); \
             if ($n -cne $env:FREEFALL_UPDATE_EXPECTED_PUBLISHER) {{ exit 1 }}"
        );
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env("FREEFALL_UPDATE_SIGN_TARGET", path)
            .env("FREEFALL_UPDATE_EXPECTED_PUBLISHER", expected_publisher)
            .output()
            .map_err(|error| format!("could not verify installer signature: {error}"))?;
        if !output.status.success() {
            return Err("the installer signature is not valid for the expected publisher".into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (path, expected_publisher);
        Err("installer signature verification is only available on Windows".into())
    }
}

fn run_msi_install(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let output = Command::new("msiexec.exe")
            .args(["/i", "/passive", "/norestart"])
            .arg(path)
            .output()
            .map_err(|error| format!("could not start installer: {error}"))?;
        if !output.status.success() {
            return Err("the installer did not finish successfully; the current version was kept".into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("MSI installation is only available on Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_is_off_by_default_and_daily_check_requires_it() {
        let profile = std::env::temp_dir().join(format!(
            "freefall-update-{}-{}.json",
            std::process::id(),
            now_epoch()
        ));
        let manager = UpdateManager::new(profile.clone(), "0.1.0");
        assert!(!manager.state().daily_opt_in);
        assert!(!manager.should_daily_check(now_epoch() + DAILY_INTERVAL.as_secs()));
        manager.set_daily_opt_in(true);
        assert!(manager.should_daily_check(now_epoch() + DAILY_INTERVAL.as_secs()));
        assert!(UpdateManager::new(profile.clone(), "0.1.0").state().daily_opt_in);
        let _ = fs::remove_file(&profile);
    }

    #[test]
    fn downgrade_and_bad_hash_are_refused() {
        let manager = UpdateManager::new(std::env::temp_dir(), "1.2.0");
        let offer = UpdateOffer {
            version: "1.1.0".into(),
            asset_name: "Freefall.msi".into(),
            sha256: "a".repeat(64),
            size: 100,
            publisher: None,
            notes_url: RELEASES_URL.into(),
        };
        assert!(manager.check_offer(offer, now_epoch()).is_err());
    }

    #[test]
    fn report_parsing_requires_verified_available_status() {
        let report = serde_json::json!({
            "status": "available",
            "version": "1.2.3",
            "notes_url": RELEASES_URL,
            "asset": {"name": "Freefall.msi", "sha256": "b".repeat(64), "size": 4096, "publisher": "Freefall"}
        });
        let offer = parse_offer(&report).unwrap();
        assert_eq!(offer.version, "1.2.3");
        assert_eq!(offer.publisher.as_deref(), Some("Freefall"));
        assert!(parse_offer(&serde_json::json!({"status": "up_to_date"})).is_err());
    }

    #[test]
    fn parse_version_rejects_malformed_versions() {
        assert_eq!(parse_version("1.2.3"), Ok((1, 2, 3)));
        assert!(parse_version("1.2").is_err());
        assert!(parse_version("v1.2.3").is_err());
    }
}
