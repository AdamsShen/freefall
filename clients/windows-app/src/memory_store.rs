use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 64 * 1024;
pub const MAX_TASKS: usize = 12;
pub const MAX_PREFERENCES: usize = 12;
pub const MAX_ENTRY_CHARS: usize = 200;
pub const MAX_CONTEXT_CHARS: usize = 1_500;
pub const RECIPIENT_SCOPE: &str = "planner";

static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

pub fn disclosure_recipient() -> &'static str {
    RECIPIENT_SCOPE
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryEntry {
    pub text: String,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryContents {
    #[serde(default)]
    pub tasks: Vec<MemoryEntry>,
    #[serde(default)]
    pub preferences: Vec<MemoryEntry>,
}

impl MemoryContents {
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.preferences.is_empty()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryFile {
    version: u32,
    #[serde(default)]
    tasks: Vec<MemoryEntry>,
    #[serde(default)]
    preferences: Vec<MemoryEntry>,
}

struct State {
    contents: MemoryContents,
    writable: bool,
    warning: Option<String>,
}

pub struct MemoryStore {
    path: PathBuf,
    state: Mutex<State>,
}

impl MemoryStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_MEMORY_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("memory.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let state = match read(&path) {
            Ok(contents) => State {
                contents,
                writable: true,
                warning: None,
            },
            Err(ReadFailure::Missing) => State {
                contents: MemoryContents::default(),
                writable: true,
                warning: None,
            },
            Err(ReadFailure::Invalid(error)) => State {
                contents: MemoryContents::default(),
                writable: false,
                warning: Some(error),
            },
        };
        Self {
            path,
            state: Mutex::new(state),
        }
    }

    pub fn contents(&self) -> MemoryContents {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contents
            .clone()
    }

    pub fn context(&self) -> String {
        Self::context_for(&self.contents())
    }

    pub fn warning(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .warning
            .clone()
    }

    pub fn record(&self, task: &str, now_ms: u64) -> Result<MemoryContents, String> {
        let preference = stated_preference(task).and_then(|value| clean(&value));
        let Some(task) = clean(task) else {
            return Ok(self.contents());
        };
        self.record_cleaned(task, preference, now_ms)
    }

    fn record_cleaned(&self, task: String, preference: Option<String>, now_ms: u64) -> Result<MemoryContents, String> {
        let _lock = lock_store(&self.path)?;
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if !state.writable {
            return Err("memory file uses an invalid or unsupported format and was not overwritten".into());
        }
        let mut next = state.contents.clone();
        next.tasks
            .retain(|entry| entry.text.to_lowercase() != task.to_lowercase());
        next.tasks.insert(
            0,
            MemoryEntry {
                text: task,
                at_ms: now_ms,
            },
        );
        next.tasks.truncate(MAX_TASKS);
        if let Some(preference) = preference {
            next.preferences
                .retain(|entry| entry.text.to_lowercase() != preference.to_lowercase());
            next.preferences.insert(
                0,
                MemoryEntry {
                    text: preference,
                    at_ms: now_ms,
                },
            );
            next.preferences.truncate(MAX_PREFERENCES);
        }
        write(&self.path, &next)?;
        state.contents = next.clone();
        Ok(next)
    }

    pub fn clear(&self) -> Result<bool, String> {
        let _lock = lock_store(&self.path)?;
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let removed = match fs::remove_file(&self.path) {
            Ok(()) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => return Err(format!("could not clear task memory: {error}")),
        };
        state.contents = MemoryContents::default();
        state.writable = true;
        state.warning = None;
        Ok(removed)
    }

    pub fn context_for(contents: &MemoryContents) -> String {
        if contents.is_empty() {
            return String::new();
        }
        let mut lines = Vec::with_capacity(2);
        if !contents.preferences.is_empty() {
            lines.push(format!(
                "Stated preferences: {}",
                contents
                    .preferences
                    .iter()
                    .map(|entry| entry.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ")
            ));
        }
        if !contents.tasks.is_empty() {
            lines.push(format!(
                "Recent tasks (newest first): {}",
                contents
                    .tasks
                    .iter()
                    .map(|entry| entry.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ")
            ));
        }
        lines.join("\n").chars().take(MAX_CONTEXT_CHARS).collect()
    }
}

pub fn stated_preference(text: &str) -> Option<String> {
    let text = text.trim();
    let lower = text.to_lowercase();
    for prefix in ["remember that ", "remember: ", "remember "] {
        if lower.starts_with(prefix) {
            return text.get(prefix.len()..).map(str::to_string);
        }
    }
    for prefix in [
        "i prefer ",
        "i always ",
        "i never ",
        "i like ",
        "i use ",
        "call me ",
        "always ",
        "never ",
        "my name is ",
    ] {
        if lower.starts_with(prefix) {
            return Some(text.to_string());
        }
    }
    None
}

pub fn clean(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if ["password", "passcode", "api key", "secret", "token"]
        .iter()
        .any(|word| lower.contains(word))
    {
        return None;
    }
    let cleaned = text
        .split_whitespace()
        .filter(|word| !looks_secret(word))
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        return None;
    }
    Some(cleaned.chars().take(MAX_ENTRY_CHARS).collect())
}

fn looks_secret(word: &str) -> bool {
    let core = word.trim_matches(|character: char| !character.is_alphanumeric());
    if core.chars().count() < 20
        || !core
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_./+=".contains(character))
    {
        return false;
    }
    core.chars().any(|character| character.is_ascii_digit())
        && core.chars().any(|character| character.is_ascii_alphabetic())
}

enum ReadFailure {
    Missing,
    Invalid(String),
}

fn read(path: &Path) -> Result<MemoryContents, ReadFailure> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(ReadFailure::Missing),
        Err(error) => {
            return Err(ReadFailure::Invalid(format!("could not inspect task memory: {error}")));
        }
    };
    if metadata.len() > MAX_FILE_BYTES {
        return Err(ReadFailure::Invalid(
            "task memory file is too large and was preserved".into(),
        ));
    }
    let file: MemoryFile = serde_json::from_slice(
        &fs::read(path).map_err(|error| ReadFailure::Invalid(format!("could not read task memory: {error}")))?,
    )
    .map_err(|error| ReadFailure::Invalid(format!("task memory file is invalid and was preserved: {error}")))?;
    if file.version != VERSION {
        return Err(ReadFailure::Invalid(format!(
            "task memory schema {} is unsupported; the file was preserved",
            file.version
        )));
    }
    if file.tasks.len() > MAX_TASKS
        || file.preferences.len() > MAX_PREFERENCES
        || !file
            .tasks
            .iter()
            .chain(file.preferences.iter())
            .all(|entry| valid_stored_entry(&entry.text))
    {
        return Err(ReadFailure::Invalid(
            "task memory exceeds its safety limits and was preserved".into(),
        ));
    }
    Ok(MemoryContents {
        tasks: file.tasks,
        preferences: file.preferences,
    })
}

fn valid_stored_entry(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= MAX_ENTRY_CHARS && !text.chars().any(char::is_control)
}

fn write(path: &Path, contents: &MemoryContents) -> Result<(), String> {
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the task memory folder: {error}"))?;
    }
    let bytes = serde_json::to_vec_pretty(&json!({
        "version": VERSION,
        "tasks": &contents.tasks,
        "preferences": &contents.preferences,
    }))
    .map_err(|error| format!("could not encode task memory: {error}"))?;
    let temporary = temporary_path(path);
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|error| format!("could not create a task memory update: {error}"))?;
    let result = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("could not write task memory: {error}"))
        .and_then(|()| {
            drop(file);
            replace_file(&temporary, path).map_err(|error| format!("could not replace task memory: {error}"))
        });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn temporary_path(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("memory.json");
    let sequence = NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.tmp-{}-{sequence}", std::process::id()))
}

fn lock_store(path: &Path) -> Result<File, String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the task memory folder: {error}"))?;
    }
    let mut lock_name = path.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock_path = PathBuf::from(lock_name);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|error| format!("could not open the task memory lock: {error}"))?;
    file.lock()
        .map_err(|error| format!("could not lock task memory: {error}"))?;
    Ok(file)
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
    use windows::core::PCWSTR;

    if !destination.exists() {
        return fs::rename(source, destination).map_err(|error| error.to_string());
    }
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>()
    };
    let destination = wide(destination);
    let source = wide(source);
    unsafe {
        ReplaceFileW(
            PCWSTR(destination.as_ptr()),
            PCWSTR(source.as_ptr()),
            None,
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    }
    .map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    fs::rename(source, destination).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn path(label: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-memory-{label}-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("memory.json")
    }

    #[test]
    fn remembers_tasks_preferences_and_round_trips_atomically() {
        let path = path("roundtrip");
        let store = MemoryStore::load(&path);
        let saved = store.record("I prefer concise answers in Slack", 10).unwrap();
        assert_eq!(saved.tasks[0].text, "I prefer concise answers in Slack");
        assert_eq!(saved.preferences[0].text, saved.tasks[0].text);
        store.record("Summarize the unread channel", 20).unwrap();
        store.record("summarize the unread channel", 30).unwrap();
        let loaded = MemoryStore::load(&path).contents();
        assert_eq!(loaded.tasks.len(), 2);
        assert_eq!(loaded.tasks[0].at_ms, 30);
        assert_eq!(loaded.preferences.len(), 1);
        assert!(store.context().contains("Stated preferences:"));
        assert!(store.context().contains("Recent tasks (newest first):"));
        assert!(store.clear().unwrap());
        assert!(!store.clear().unwrap());
        assert!(!path.exists());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn drops_secrets_and_enforces_entry_and_context_limits() {
        let path = path("bounded");
        let store = MemoryStore::load(&path);
        assert!(store.record("my password is hunter2", 1).unwrap().is_empty());
        let secret = format!("sk-proj-{}", "a1".repeat(18));
        let saved = store.record(&format!("keep this {secret} visible"), 2).unwrap();
        assert_eq!(saved.tasks[0].text, "keep this visible");
        for index in 0..20 {
            store
                .record(&format!("task {index} {}", "x".repeat(260)), index)
                .unwrap();
        }
        let contents = store.contents();
        assert_eq!(contents.tasks.len(), MAX_TASKS);
        assert!(
            contents
                .tasks
                .iter()
                .all(|entry| entry.text.chars().count() <= MAX_ENTRY_CHARS)
        );
        assert!(store.context().chars().count() <= MAX_CONTEXT_CHARS);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn invalid_or_newer_files_are_preserved_until_explicit_clear() {
        let path = path("invalid");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"version":2,"tasks":[],"preferences":[]}"#).unwrap();
        let before = fs::read(&path).unwrap();
        let store = MemoryStore::load(&path);
        assert!(store.warning().is_some());
        assert!(store.record("new task", 1).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(store.clear().unwrap());
        assert!(!path.exists());
        assert!(store.record("new task", 2).is_ok());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
