use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 128 * 1024;
pub const MAX_APPS: usize = 10;
pub const MAX_LINES: usize = 5;
pub const MAX_CHARS: usize = 200;
pub const MAX_APP_NAME: usize = 256;
pub const RECIPIENT_SCOPE: &str = "planner";

static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppNotesSnapshot {
    pub apps: BTreeMap<String, Vec<String>>,
}

impl AppNotesSnapshot {
    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }
}

fn default_version() -> u32 {
    VERSION
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotesFile {
    #[serde(default = "default_version")]
    version: u32,
    apps: BTreeMap<String, Vec<String>>,
}

pub struct AppNotesStore {
    path: PathBuf,
}

impl AppNotesStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_APP_NOTES_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("app-notes.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn snapshot(&self) -> Result<AppNotesSnapshot, String> {
        Ok(AppNotesSnapshot {
            apps: read(&self.path)?,
        })
    }

    pub fn for_app(&self, app: &str) -> Option<(String, Vec<String>)> {
        let key = app_key(app);
        if key.is_empty() {
            return None;
        }
        let notes = read(&self.path).ok()?;
        notes.into_iter().find(|(stored, _)| app_key(stored) == key)
    }

    pub fn add(&self, app: &str, line: &str) -> Result<(String, Vec<String>), String> {
        let app = validate_app(app)?;
        let line = validate_line(line)?;
        let _lock = lock_store(&self.path)?;
        let mut notes = read(&self.path)?;
        let key = app_key(&app);
        let stored = notes.keys().find(|stored| app_key(stored) == key).cloned();
        let stored = match stored {
            Some(stored) => stored,
            None => {
                if notes.len() >= MAX_APPS {
                    return Err(format!("notes are kept for at most {MAX_APPS} apps; remove one first"));
                }
                notes.insert(app.clone(), Vec::new());
                app
            }
        };
        let app_notes = notes.entry(stored.clone()).or_default();
        if app_notes.contains(&line) {
            return Err(format!("{stored} already has that note"));
        }
        if app_notes.len() >= MAX_LINES {
            return Err(format!("{stored} already has {MAX_LINES} notes; remove some first"));
        }
        app_notes.push(line);
        let added = app_notes.clone();
        write(&self.path, &notes)?;
        Ok((stored, added))
    }

    pub fn remove(&self, app: &str) -> Result<Option<String>, String> {
        let key = app_key(app);
        if key.is_empty() {
            return Ok(None);
        }
        let _lock = lock_store(&self.path)?;
        let mut notes = read(&self.path)?;
        let Some(stored) = notes.keys().find(|stored| app_key(stored) == key).cloned() else {
            return Ok(None);
        };
        notes.remove(&stored);
        write(&self.path, &notes)?;
        Ok(Some(stored))
    }

    pub fn clear(&self) -> Result<bool, String> {
        let _lock = lock_store(&self.path)?;
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("could not clear per-app notes: {error}")),
        }
    }
}

pub fn disclosure_recipient() -> &'static str {
    RECIPIENT_SCOPE
}

pub fn app_key(name: &str) -> String {
    let mut key = name.trim().to_lowercase();
    for suffix in [".app", ".exe"] {
        if let Some(stripped) = key.strip_suffix(suffix) {
            key = stripped.to_string();
        }
    }
    key.trim().to_string()
}

fn validate_app(name: &str) -> Result<String, String> {
    let name = name.trim();
    if app_key(name).is_empty() {
        return Err("app name is empty".into());
    }
    if name.chars().count() > MAX_APP_NAME || !name.chars().all(is_printable_text) {
        return Err(format!(
            "app name must be printable and at most {MAX_APP_NAME} characters"
        ));
    }
    Ok(name.to_string())
}

fn validate_line(line: &str) -> Result<String, String> {
    let line = line.trim();
    if line.is_empty() {
        return Err("note is empty".into());
    }
    if !line.chars().all(is_printable_text) {
        return Err("a note is one line of plain text".into());
    }
    if line.chars().count() > MAX_CHARS {
        return Err(format!("a note is at most {MAX_CHARS} characters"));
    }
    Ok(line.to_string())
}

fn is_printable_text(character: char) -> bool {
    if character == ' ' {
        return true;
    }
    if character.is_control() || character.is_whitespace() {
        return false;
    }
    !matches!(
        character,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

fn read(path: &Path) -> Result<BTreeMap<String, Vec<String>>, String> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(format!("cannot read per-app notes: {error}")),
    };
    if metadata.len() > MAX_FILE_BYTES {
        return Err("per-app notes file is too large".into());
    }
    let file: NotesFile =
        serde_json::from_slice(&fs::read(path).map_err(|error| format!("cannot read per-app notes: {error}"))?)
            .map_err(|error| format!("cannot read per-app notes: {error}"))?;
    if file.version != VERSION {
        return Err(format!(
            "unsupported app-notes version {}; the file was preserved",
            file.version
        ));
    }
    let mut notes = BTreeMap::new();
    for (name, lines) in file.apps {
        if notes.len() >= MAX_APPS {
            break;
        }
        let Ok(name) = validate_app(&name) else {
            continue;
        };
        let kept = lines
            .into_iter()
            .filter_map(|line| validate_line(&line).ok())
            .take(MAX_LINES)
            .collect::<Vec<_>>();
        if !kept.is_empty() {
            notes.insert(name, kept);
        }
    }
    Ok(notes)
}

fn write(path: &Path, notes: &BTreeMap<String, Vec<String>>) -> Result<(), String> {
    if notes.is_empty() {
        return match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("could not remove empty per-app notes: {error}")),
        };
    }
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the per-app notes folder: {error}"))?;
    }
    let bytes = serde_json::to_vec_pretty(&NotesFile {
        version: VERSION,
        apps: notes.clone(),
    })
    .map_err(|error| format!("could not encode per-app notes: {error}"))?;
    let temporary = temporary_path(path);
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|error| format!("could not create a per-app notes update: {error}"))?;
    let result = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("could not write per-app notes: {error}"))
        .and_then(|()| {
            drop(file);
            replace_file(&temporary, path).map_err(|error| format!("could not replace per-app notes: {error}"))
        });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn temporary_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("app-notes.json");
    let sequence = NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.tmp-{}-{sequence}", std::process::id()))
}

fn lock_store(path: &Path) -> Result<File, String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the per-app notes folder: {error}"))?;
    }
    let mut lock_name: OsString = path.as_os_str().to_os_string();
    lock_name.push(".lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(PathBuf::from(lock_name))
        .map_err(|error| format!("could not open the per-app notes lock: {error}"))?;
    file.lock()
        .map_err(|error| format!("could not lock per-app notes: {error}"))?;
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
                "freefall-app-notes-{label}-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("app-notes.json")
    }

    #[test]
    fn adds_lists_matches_aliases_and_removes_notes() {
        let path = path("crud");
        let store = AppNotesStore::load(&path);
        assert_eq!(
            store.add("Mail", "Sign with Sam").unwrap(),
            ("Mail".into(), vec!["Sign with Sam".into()])
        );
        let (stored, lines) = store.add("mail.exe", "Reply in the thread").unwrap();
        assert_eq!(stored, "Mail");
        assert_eq!(lines, vec!["Sign with Sam", "Reply in the thread"]);
        assert_eq!(store.for_app("MAIL.APP"), Some(("Mail".into(), lines.clone())));
        assert!(store.add("Mail.app", "Sign with Sam").is_err());
        store.add("mail", "Sign with Sam".to_uppercase().as_str()).unwrap();
        assert_eq!(store.snapshot().unwrap().apps["Mail"].len(), 3);
        assert_eq!(store.remove("mail.exe").unwrap(), Some("Mail".into()));
        assert!(!path.exists());
        assert_eq!(store.remove("Mail").unwrap(), None);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn enforces_caps_and_rejects_unprintable_input_before_writing() {
        let path = path("limits");
        let store = AppNotesStore::load(&path);
        for index in 0..MAX_APPS {
            store.add(&format!("App {index}"), "note").unwrap();
        }
        assert!(store.add("One too many", "note").is_err());
        for index in 0..MAX_LINES - 1 {
            store.add("App 0", &format!("another {index}")).unwrap();
        }
        assert!(store.add("App 0", "one more").is_err());
        assert!(store.add("App 1", &"x".repeat(MAX_CHARS)).is_ok());
        assert!(store.add("App 1", &"x".repeat(MAX_CHARS + 1)).is_err());
        for (app, note) in [
            ("", "note"),
            ("Mail\nFolder", "note"),
            ("Mail\u{200b}", "note"),
            ("Mail", ""),
            ("Mail", "first line\nsecond line"),
            ("Mail", "zero\u{202e}width"),
        ] {
            assert!(store.add(app, note).is_err());
        }
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn broken_or_newer_files_are_never_overwritten_but_explicit_clear_works() {
        let path = path("preserved");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let newer = br#"{"version":2,"apps":{"Mail":["First"]},"newField":"keep me"}"#;
        fs::write(&path, newer).unwrap();
        let store = AppNotesStore::load(&path);
        assert_eq!(store.for_app("Mail"), None);
        assert!(store.add("Mail", "Second").is_err());
        assert_eq!(fs::read(&path).unwrap(), newer);
        assert!(store.clear().unwrap());
        assert!(!path.exists());
        assert!(!store.clear().unwrap());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn versionless_files_are_read_and_upgraded_in_the_brain_compatible_shape() {
        let path = path("versionless");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"apps":{"Mail":["First"]}}"#).unwrap();
        let store = AppNotesStore::load(&path);
        assert_eq!(
            store.add("mail", "Second").unwrap(),
            ("Mail".into(), vec!["First".into(), "Second".into()])
        );
        let raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["apps"]["Mail"][1], "Second");
        assert_eq!(disclosure_recipient(), "planner");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
