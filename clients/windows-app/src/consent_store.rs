use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    version: u32,
    disclosure_accepted: bool,
}

pub fn default_path() -> PathBuf {
    if let Some(path) = std::env::var_os("FREEFALL_CONSENT_PATH") {
        return PathBuf::from(path);
    }
    HistoryStore::default_path().with_file_name("consent.json")
}

pub fn accepted(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if metadata.len() > MAX_FILE_BYTES {
        return false;
    }
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok())
        .is_some_and(|record| record.version == VERSION && record.disclosure_accepted)
}

pub fn accept(path: &Path) -> Result<(), String> {
    write(
        path,
        &Record {
            version: VERSION,
            disclosure_accepted: true,
        },
    )
}

pub fn clear(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("could not clear the saved screen disclosure: {error}")),
    }
}

fn write(path: &Path, record: &Record) -> Result<(), String> {
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the consent folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| format!("could not save screen disclosure: {error}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| format!("could not replace screen disclosure: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("could not finish saving screen disclosure: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-consent-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("consent.json")
    }

    #[test]
    fn remembers_and_clears_the_screen_disclosure() {
        let path = path();
        assert!(!accepted(&path));
        accept(&path).unwrap();
        assert!(accepted(&path));
        clear(&path).unwrap();
        assert!(!accepted(&path));
        clear(&path).unwrap();
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn invalid_versions_and_malformed_files_do_not_count_as_consent() {
        let path = path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"version":2,"disclosure_accepted":true}"#).unwrap();
        assert!(!accepted(&path));
        fs::write(&path, b"not json").unwrap();
        assert!(!accepted(&path));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
