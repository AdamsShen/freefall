use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use freefall_windows::keys::{Vk, virtual_key};
use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;
const MOD_CONTROL: u32 = 0x0002;
const MOD_ALT: u32 = 0x0001;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ShortcutSettings {
    pub talk: String,
    pub stop: Option<String>,
    pub open: Option<String>,
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            talk: "ctrl+shift+space".into(),
            stop: None,
            open: Some("ctrl+alt+space".into()),
        }
    }
}

impl ShortcutSettings {
    pub fn normalize(self) -> Result<Self, String> {
        let talk = ShortcutSpec::parse(&self.talk, "talk")?.canonical;
        let stop = self
            .stop
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| ShortcutSpec::parse(value, "stop").map(|spec| spec.canonical))
            .transpose()?;
        let open = self
            .open
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| ShortcutSpec::parse(value, "open").map(|spec| spec.canonical))
            .transpose()?;
        if stop.as_ref() == Some(&talk) {
            return Err("talk and stop need different shortcuts".into());
        }
        if open.as_ref() == Some(&talk) {
            return Err("talk and open need different shortcuts".into());
        }
        if open.as_ref().is_some() && open == stop {
            return Err("stop and open need different shortcuts".into());
        }
        Ok(Self { talk, stop, open })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutSpec {
    pub canonical: String,
    pub keys: Vec<u16>,
    pub modifiers: u32,
    pub main: u16,
}

impl ShortcutSpec {
    pub fn parse(spec: &str, role: &str) -> Result<Self, String> {
        let mut control = false;
        let mut alt = false;
        let mut shift = false;
        let mut windows = false;
        let mut main = None;

        for raw in spec.split('+').map(str::trim).filter(|part| !part.is_empty()) {
            match raw.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => control = true,
                "alt" | "option" => alt = true,
                "shift" => shift = true,
                "win" | "windows" | "cmd" | "meta" | "super" => windows = true,
                _ => {
                    if main.is_some() {
                        return Err(format!("{role} shortcut needs one non-modifier key"));
                    }
                    let Vk::Code(code) = virtual_key(raw)? else {
                        return Err(format!("{role} shortcut needs a supported key: {raw}"));
                    };
                    if [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C].contains(&code) {
                        return Err(format!("{role} shortcut needs one non-modifier key"));
                    }
                    main = Some(code);
                }
            }
        }

        let main = main.ok_or_else(|| format!("{role} shortcut needs a key"))?;
        if main == 0x1B {
            return Err("Esc is kept for stopping: press Esc twice at any time".into());
        }
        let is_function_key = (0x70..=0x7B).contains(&main);
        if !control && !alt && !windows && !is_function_key {
            return Err(format!(
                "{role} shortcut needs Ctrl, Alt, or Windows so normal typing never triggers it"
            ));
        }

        let mut names = Vec::new();
        let mut modifiers = 0;
        if control {
            names.push("ctrl");
            modifiers |= MOD_CONTROL;
        }
        if alt {
            names.push("alt");
            modifiers |= MOD_ALT;
        }
        if shift {
            names.push("shift");
            modifiers |= MOD_SHIFT;
        }
        if windows {
            names.push("win");
            modifiers |= MOD_WIN;
        }
        let key_name = spec
            .split('+')
            .map(str::trim)
            .find(|part| {
                !matches!(
                    part.to_ascii_lowercase().as_str(),
                    "ctrl" | "control" | "alt" | "option" | "shift" | "win" | "windows" | "cmd" | "meta" | "super"
                )
            })
            .unwrap_or_default()
            .to_ascii_lowercase();
        names.push(&key_name);
        let canonical = names.join("+");
        const RESERVED: &[(&str, &str)] = &[
            ("win+l", "Windows Lock"),
            ("win+tab", "Task View"),
            ("alt+tab", "app switching"),
            ("alt+f4", "closing the active window"),
            ("ctrl+shift+escape", "Task Manager"),
            ("ctrl+alt+delete", "Windows security"),
            ("win+d", "Show desktop"),
            ("win+e", "File Explorer"),
            ("win+r", "Run"),
            ("win+s", "Windows Search"),
            ("win+a", "Quick Settings"),
            ("win+i", "Windows Settings"),
            ("win+v", "Clipboard history"),
            ("win+x", "Quick Link"),
        ];
        if let Some((_, owner)) = RESERVED.iter().find(|(combo, _)| *combo == canonical) {
            return Err(format!("{canonical} is reserved by Windows for {owner}"));
        }

        let mut keys = Vec::new();
        if control {
            keys.push(0xA2);
        }
        if alt {
            keys.push(0xA4);
        }
        if shift {
            keys.push(0xA0);
        }
        if windows {
            keys.push(0x5B);
        }
        keys.push(main);
        Ok(Self {
            canonical,
            keys,
            modifiers,
            main,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    version: u32,
    settings: ShortcutSettings,
}

pub struct ShortcutStore {
    path: PathBuf,
    settings: Mutex<ShortcutSettings>,
}

impl ShortcutStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_SHORTCUT_SETTINGS_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("shortcuts.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let settings = read(&path).unwrap_or_default();
        Self {
            path,
            settings: Mutex::new(settings),
        }
    }

    pub fn current(&self) -> ShortcutSettings {
        self.settings.lock().unwrap_or_else(|error| error.into_inner()).clone()
    }

    pub fn save(&self, settings: ShortcutSettings) -> Result<ShortcutSettings, String> {
        let settings = settings.normalize()?;
        write(&self.path, &settings)?;
        *self.settings.lock().unwrap_or_else(|error| error.into_inner()) = settings.clone();
        Ok(settings)
    }
}

fn read(path: &Path) -> Option<ShortcutSettings> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (record.version == VERSION)
        .then(|| record.settings.normalize().ok())
        .flatten()
}

fn write(path: &Path, settings: &ShortcutSettings) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create the shortcut settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        settings: settings.clone(),
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| format!("could not save shortcuts: {error}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| format!("could not replace shortcuts: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("could not finish saving shortcuts: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-shortcuts-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("shortcuts.json")
    }

    #[test]
    fn defaults_and_custom_bindings_normalize_and_persist() {
        let path = path();
        let store = ShortcutStore::load(&path);
        assert_eq!(store.current(), ShortcutSettings::default());
        let saved = store
            .save(ShortcutSettings {
                talk: " Shift + Control + F9 ".into(),
                stop: Some("Control+Alt+S".into()),
                open: Some("Meta+J".into()),
            })
            .unwrap();
        assert_eq!(saved.talk, "ctrl+shift+f9");
        assert_eq!(saved.stop.as_deref(), Some("ctrl+alt+s"));
        assert_eq!(saved.open.as_deref(), Some("win+j"));
        assert_eq!(ShortcutStore::load(&path).current(), saved);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn duplicate_unsafe_and_reserved_shortcuts_are_refused_without_changing_current() {
        let path = path();
        let store = ShortcutStore::load(&path);
        let before = store.current();
        for settings in [
            ShortcutSettings {
                talk: "ctrl+shift+space".into(),
                stop: Some("control+shift+space".into()),
                open: None,
            },
            ShortcutSettings {
                talk: "escape".into(),
                stop: None,
                open: None,
            },
            ShortcutSettings {
                talk: "a".into(),
                stop: None,
                open: None,
            },
            ShortcutSettings {
                talk: "win+l".into(),
                stop: None,
                open: None,
            },
        ] {
            assert!(store.save(settings).is_err());
            assert_eq!(store.current(), before);
        }
        assert!(!fs::read_to_string(&path).unwrap_or_default().contains("win+l"));
    }

    #[test]
    fn malformed_files_fall_back_to_safe_defaults() {
        let path = path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"not json").unwrap();
        assert_eq!(ShortcutStore::load(&path).current(), ShortcutSettings::default());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
