use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 16 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PermissionSettings {
    pub configured: bool,
    pub screen_share: bool,
    pub microphone: bool,
    pub drive: bool,
    pub live: bool,
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    #[serde(flatten)]
    settings: PermissionSettings,
}

pub fn default_path() -> PathBuf {
    if let Some(path) = std::env::var_os("FREEFALL_PERMISSIONS_PATH") {
        return PathBuf::from(path);
    }
    HistoryStore::default_path().with_file_name("permissions.json")
}

pub fn load(path: &Path) -> PermissionSettings {
    let Ok(metadata) = fs::metadata(path) else {
        return PermissionSettings::default();
    };
    if metadata.len() > MAX_FILE_BYTES {
        return PermissionSettings::default();
    }
    let Ok(bytes) = fs::read(path) else {
        return PermissionSettings::default();
    };
    let Ok(record) = serde_json::from_slice::<Record>(&bytes) else {
        return PermissionSettings::default();
    };
    if record.version != VERSION {
        return PermissionSettings::default();
    }
    record.settings
}

pub fn save(path: &Path, settings: PermissionSettings) -> Result<PermissionSettings, String> {
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the permissions folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        settings,
    })
    .map_err(|error| format!("could not encode permissions: {error}"))?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temporary, bytes).map_err(|error| format!("could not save permissions: {error}"))?;
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("could not replace permissions: {error}"));
    }
    Ok(settings)
}

pub fn clear(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("could not clear saved permissions: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir()
            .join(format!("freefall-permissions-{}-{unique}", std::process::id()))
            .join("permissions.json")
    }

    #[test]
    fn permissions_round_trip_and_default_when_missing() {
        let path = path();
        assert_eq!(load(&path), PermissionSettings::default());
        let settings = PermissionSettings {
            configured: true,
            screen_share: true,
            microphone: true,
            drive: true,
            live: false,
        };
        assert_eq!(save(&path, settings).unwrap(), settings);
        assert_eq!(load(&path), settings);
        clear(&path).unwrap();
        assert_eq!(load(&path), PermissionSettings::default());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn malformed_and_unknown_versions_reset_all_permissions() {
        let path = path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"not json").unwrap();
        assert_eq!(load(&path), PermissionSettings::default());
        fs::write(&path, br#"{"version":99,"screenShare":true}"#).unwrap();
        assert_eq!(load(&path), PermissionSettings::default());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
