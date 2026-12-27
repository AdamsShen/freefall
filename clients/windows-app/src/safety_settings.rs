use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;
static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SafetySettings {
    pub confirm_risky: bool,
    pub countdown_s: u8,
}

impl Default for SafetySettings {
    fn default() -> Self {
        Self {
            confirm_risky: true,
            countdown_s: 3,
        }
    }
}

impl SafetySettings {
    pub fn normalize(self) -> Self {
        Self {
            confirm_risky: self.confirm_risky,
            countdown_s: self.countdown_s.clamp(1, 10),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    version: u32,
    settings: SafetySettings,
}

pub struct SafetySettingsStore {
    path: PathBuf,
    settings: Mutex<SafetySettings>,
}

impl SafetySettingsStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_SAFETY_SETTINGS_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("safety.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let settings = read(&path).unwrap_or_default().normalize();
        Self {
            path,
            settings: Mutex::new(settings),
        }
    }

    pub fn current(&self) -> SafetySettings {
        *self.settings.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn save(&self, settings: SafetySettings) -> Result<SafetySettings, String> {
        let settings = settings.normalize();
        write(&self.path, settings)?;
        *self.settings.lock().unwrap_or_else(|error| error.into_inner()) = settings;
        Ok(settings)
    }
}

fn read(path: &Path) -> Option<SafetySettings> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (record.version == VERSION).then_some(record.settings)
}

fn write(path: &Path, settings: SafetySettings) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the safety settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        settings,
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_file_name(format!(
        ".{}.tmp-{}-{}",
        path.file_name().and_then(|name| name.to_str()).unwrap_or("safety.json"),
        std::process::id(),
        NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temporary, bytes).map_err(|error| format!("could not save safety settings: {error}"))?;
    if path.exists() {
        if let Err(error) = fs::remove_file(path) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("could not replace safety settings: {error}"));
        }
    }
    fs::rename(&temporary, path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("could not finish saving safety settings: {error}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-safety-settings-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("safety.json")
    }

    #[test]
    fn risky_confirmation_defaults_on_and_countdown_is_clamped() {
        let path = path();
        let store = SafetySettingsStore::load(&path);
        assert_eq!(store.current(), SafetySettings::default());
        let saved = store
            .save(SafetySettings {
                confirm_risky: false,
                countdown_s: 99,
            })
            .unwrap();
        assert!(!saved.confirm_risky);
        assert_eq!(saved.countdown_s, 10);
        assert_eq!(SafetySettingsStore::load(&path).current(), saved);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn malformed_or_unknown_files_restore_safe_defaults() {
        let path = path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            br#"{"version":9,"settings":{"confirmRisky":false,"countdownS":1}}"#,
        )
        .unwrap();
        assert_eq!(SafetySettingsStore::load(&path).current(), SafetySettings::default());
        fs::write(&path, b"not json").unwrap();
        assert_eq!(SafetySettingsStore::load(&path).current(), SafetySettings::default());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
