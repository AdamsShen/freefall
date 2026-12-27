use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 2;
const MAX_FILE_BYTES: u64 = 16 * 1024;
const MAX_RECIPIENTS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    version: u32,
    disclosure_accepted: bool,
    recipients: Vec<String>,
    accepted_at_ms: u64,
}

pub fn default_path() -> PathBuf {
    if let Some(path) = std::env::var_os("FREEFALL_CONSENT_PATH") {
        return PathBuf::from(path);
    }
    HistoryStore::default_path().with_file_name("consent.json")
}

fn read(path: &Path) -> Option<Record> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (record.version == VERSION
        && record.disclosure_accepted
        && record.recipients.len() <= MAX_RECIPIENTS
        && record.recipients.iter().all(|recipient| valid_recipient(recipient)))
    .then_some(record)
}

pub fn accepted_recipients(path: &Path) -> Vec<String> {
    read(path).map(|record| record.recipients).unwrap_or_default()
}

pub fn covers(accepted: &[String], current: &[String]) -> bool {
    !current.is_empty() && current.iter().all(|recipient| accepted.contains(recipient))
}

pub fn accepted_for(path: &Path, current: &[String]) -> bool {
    covers(&accepted_recipients(path), current)
}

pub fn accept(path: &Path, recipients: &[String]) -> Result<(), String> {
    if recipients.is_empty()
        || recipients.len() > MAX_RECIPIENTS
        || recipients.iter().any(|recipient| !valid_recipient(recipient))
    {
        return Err("the current data recipients are invalid".into());
    }
    let mut recipients = recipients.to_vec();
    recipients.sort();
    recipients.dedup();
    write(
        path,
        &Record {
            version: VERSION,
            disclosure_accepted: true,
            recipients,
            accepted_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX),
        },
    )
}

pub fn clear(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("could not clear the saved data disclosure: {error}")),
    }
}

fn valid_recipient(recipient: &str) -> bool {
    !recipient.is_empty()
        && recipient.len() <= 80
        && recipient
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-' | b'.'))
}

fn write(path: &Path, record: &Record) -> Result<(), String> {
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the consent folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temporary, bytes).map_err(|error| format!("could not save data disclosure: {error}"))?;
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("could not replace data disclosure: {error}"));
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
                "freefall-consent-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("consent.json")
    }

    #[test]
    fn consent_is_limited_to_the_exact_recipient_set() {
        let path = path();
        let planner = vec!["planner:gemini".to_string()];
        assert!(!accepted_for(&path, &planner));
        accept(&path, &planner).unwrap();
        assert!(accepted_for(&path, &planner));
        assert!(!accepted_for(
            &path,
            &["planner:gemini".into(), "live:openai_realtime".into()]
        ));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("planner:gemini"));
        assert!(!text.contains("api_key"));
        clear(&path).unwrap();
        assert!(!accepted_for(&path, &planner));
        clear(&path).unwrap();
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn legacy_boolean_and_malformed_files_require_fresh_consent() {
        let path = path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"version":1,"disclosure_accepted":true}"#).unwrap();
        assert!(!accepted_for(&path, &["planner:openai".into()]));
        fs::write(&path, b"not json").unwrap();
        assert!(accepted_recipients(&path).is_empty());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
