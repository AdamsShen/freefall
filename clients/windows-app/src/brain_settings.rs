use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BrainRuntimeSettings {
    pub auto_start: bool,
}

impl Default for BrainRuntimeSettings {
    fn default() -> Self {
        Self { auto_start: true }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    version: u32,
    settings: BrainRuntimeSettings,
}

pub struct BrainSettingsStore {
    path: PathBuf,
    settings: Mutex<BrainRuntimeSettings>,
}

impl BrainSettingsStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_BRAIN_SETTINGS_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("brain.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let settings = read(&path).unwrap_or_default();
        Self {
            path,
            settings: Mutex::new(settings),
        }
    }

    pub fn current(&self) -> BrainRuntimeSettings {
        *self.settings.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn save(&self, settings: BrainRuntimeSettings) -> Result<BrainRuntimeSettings, String> {
        write(&self.path, settings)?;
        *self.settings.lock().unwrap_or_else(|error| error.into_inner()) = settings;
        Ok(settings)
    }
}

fn read(path: &Path) -> Option<BrainRuntimeSettings> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (record.version == VERSION).then_some(record.settings)
}

fn write(path: &Path, settings: BrainRuntimeSettings) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the brain settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        settings,
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| format!("could not save brain settings: {error}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| format!("could not replace brain settings: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("could not finish saving brain settings: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-brain-settings-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("brain.json")
    }

    #[test]
    fn automatic_start_defaults_on_and_persists_the_choice() {
        let path = path();
        let store = BrainSettingsStore::load(&path);
        assert!(store.current().auto_start);
        let saved = store.save(BrainRuntimeSettings { auto_start: false }).unwrap();
        assert!(!saved.auto_start);
        assert!(!BrainSettingsStore::load(&path).current().auto_start);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn malformed_or_unknown_files_safely_keep_automatic_start_on() {
        let path = path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"version":9,"settings":{"autoStart":false}}"#).unwrap();
        assert!(BrainSettingsStore::load(&path).current().auto_start);
        fs::write(&path, b"not json").unwrap();
        assert!(BrainSettingsStore::load(&path).current().auto_start);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
