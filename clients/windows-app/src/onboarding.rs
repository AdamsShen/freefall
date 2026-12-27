use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;
pub const STEPS: [&str; 5] = ["welcome", "share", "permissions", "voice", "practice"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingStatus {
    pub completed: bool,
    pub step: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    version: u32,
    completed: bool,
    step: String,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            version: VERSION,
            completed: false,
            step: STEPS[0].into(),
        }
    }
}

impl Record {
    fn status(&self) -> OnboardingStatus {
        OnboardingStatus {
            completed: self.completed,
            step: self.step.clone(),
        }
    }
}

pub struct OnboardingStore {
    path: PathBuf,
    record: Mutex<Record>,
}

impl OnboardingStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_ONBOARDING_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("onboarding.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let record = read(&path).unwrap_or_default();
        Self {
            path,
            record: Mutex::new(record),
        }
    }

    pub fn status(&self) -> OnboardingStatus {
        self.record.lock().unwrap_or_else(|error| error.into_inner()).status()
    }

    pub fn save_step(&self, step: &str) -> Result<OnboardingStatus, String> {
        if !STEPS.contains(&step) {
            return Err("unknown onboarding step".into());
        }
        let mut record = self.record.lock().unwrap_or_else(|error| error.into_inner());
        let next = Record {
            version: VERSION,
            completed: false,
            step: step.into(),
        };
        write(&self.path, &next)?;
        *record = next;
        Ok(record.status())
    }

    pub fn complete(&self) -> Result<OnboardingStatus, String> {
        let mut record = self.record.lock().unwrap_or_else(|error| error.into_inner());
        let next = Record {
            version: VERSION,
            completed: true,
            step: "complete".into(),
        };
        write(&self.path, &next)?;
        *record = next;
        Ok(record.status())
    }

    pub fn reset(&self) -> Result<OnboardingStatus, String> {
        let mut record = self.record.lock().unwrap_or_else(|error| error.into_inner());
        let next = Record::default();
        write(&self.path, &next)?;
        *record = next;
        Ok(record.status())
    }
}

fn read(path: &Path) -> Option<Record> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (record.version == VERSION && (record.completed || STEPS.contains(&record.step.as_str()))).then_some(record)
}

fn write(path: &Path, record: &Record) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the onboarding folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temporary, bytes).map_err(|error| format!("could not save onboarding progress: {error}"))?;
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("could not replace onboarding progress: {error}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-onboarding-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("onboarding.json")
    }

    #[test]
    fn progress_survives_restart_and_completion_can_be_replayed() {
        let path = path();
        let store = OnboardingStore::load(&path);
        assert_eq!(
            store.status(),
            OnboardingStatus {
                completed: false,
                step: "welcome".into()
            }
        );
        let saved = store.save_step("permissions").unwrap();
        assert_eq!(saved.step, "permissions");
        assert_eq!(OnboardingStore::load(&path).status(), saved);
        assert!(store.complete().unwrap().completed);
        assert!(OnboardingStore::load(&path).status().completed);
        let reset = store.reset().unwrap();
        assert!(!reset.completed);
        assert_eq!(reset.step, "welcome");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn invalid_steps_and_files_resume_safely() {
        let path = path();
        let store = OnboardingStore::load(&path);
        assert!(store.save_step("skip-permissions").is_err());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"not json").unwrap();
        assert_eq!(OnboardingStore::load(&path).status().step, "welcome");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
