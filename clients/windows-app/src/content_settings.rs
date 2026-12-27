use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;
static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ContentSettings {
    pub memory_enabled: bool,
    pub app_notes_enabled: bool,
}

impl Default for ContentSettings {
    fn default() -> Self {
        Self {
            memory_enabled: true,
            app_notes_enabled: true,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    version: u32,
    settings: ContentSettings,
}

pub struct ContentSettingsStore {
    path: PathBuf,
    settings: Mutex<ContentSettings>,
}

impl ContentSettingsStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_CONTENT_SETTINGS_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("content.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let settings = read(&path).unwrap_or_default();
        Self {
            path,
            settings: Mutex::new(settings),
        }
    }

    pub fn current(&self) -> ContentSettings {
        *self.settings.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn save(&self, settings: ContentSettings) -> Result<ContentSettings, String> {
        write(&self.path, settings)?;
        *self.settings.lock().unwrap_or_else(|error| error.into_inner()) = settings;
        Ok(settings)
    }
}

fn read(path: &Path) -> Option<ContentSettings> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (record.version == VERSION).then_some(record.settings)
}

fn write(path: &Path, settings: ContentSettings) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        settings,
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_file_name(format!(
        ".{}.tmp-{}-{}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("content.json"),
        std::process::id(),
        NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temporary, bytes).map_err(|error| format!("could not save content settings: {error}"))?;
    if path.exists() {
        if let Err(error) = fs::remove_file(path) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("could not replace content settings: {error}"));
        }
    }
    fs::rename(&temporary, path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("could not finish saving content settings: {error}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-content-settings-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("content.json")
    }

    #[test]
    fn memory_and_app_notes_default_on_and_persist_independently() {
        let path = path();
        let store = ContentSettingsStore::load(&path);
        assert_eq!(store.current(), ContentSettings::default());
        let saved = store
            .save(ContentSettings {
                memory_enabled: false,
                app_notes_enabled: true,
            })
            .unwrap();
        assert!(!saved.memory_enabled);
        assert!(saved.app_notes_enabled);
        let loaded = ContentSettingsStore::load(&path);
        assert!(!loaded.current().memory_enabled);
        assert!(loaded.current().app_notes_enabled);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn malformed_or_unknown_files_fail_safe_to_both_enabled() {
        let path = path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"version":9,"settings":{"memoryEnabled":false}}"#).unwrap();
        assert_eq!(ContentSettingsStore::load(&path).current(), ContentSettings::default());
        fs::write(&path, b"not json").unwrap();
        assert_eq!(ContentSettingsStore::load(&path).current(), ContentSettings::default());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
