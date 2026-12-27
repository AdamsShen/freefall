//! Microphone choice model, persistence and fallback rules.
//!
//! This module deliberately contains no Windows API so selection behavior and
//! persisted settings can be unit-tested without audio hardware. The WASAPI
//! layer lives in `audio_win.rs` and only supplies the active input devices.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;
const MAX_SELECTION_BYTES: usize = 1024;
const FALLBACK_NAME: &str = "Microphone";

/// One active WASAPI capture endpoint as listed by Windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioInputDevice {
    /// Stable WASAPI endpoint id (`{0.0.0.00000000}.{...}`).
    pub id: String,
    /// Friendly name, disambiguated when two endpoints share one.
    pub name: String,
    /// Whether Windows currently uses this endpoint as the default capture device.
    pub is_default: bool,
}

/// Result of applying the saved microphone preference to the active devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MicrophoneSelectionStatus {
    /// No device was chosen: capture follows the Windows default.
    SystemDefault,
    /// The chosen endpoint is active and will be opened explicitly.
    Selected { id: String, name: String },
    /// The chosen endpoint is gone: capture fell back to the Windows default.
    FallbackToDefault { requested_id: String },
}

/// The endpoint to open plus the user-visible state of the choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedMicrophone {
    /// Endpoint id to open explicitly. `None` means open the system default.
    pub target_id: Option<String>,
    pub status: MicrophoneSelectionStatus,
}

impl ResolvedMicrophone {
    pub fn system_default() -> Self {
        Self {
            target_id: None,
            status: MicrophoneSelectionStatus::SystemDefault,
        }
    }
}

/// Devices, saved selection and effective route in one value for a settings UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MicrophoneSnapshot {
    pub devices: Vec<AudioInputDevice>,
    pub selected_id: Option<String>,
    pub effective_id: Option<String>,
    pub status: MicrophoneSelectionStatus,
}

/// Blank strings and surrounding whitespace are not a microphone selection.
pub fn normalize_selection(id: Option<&str>) -> Option<String> {
    let id = id?.trim();
    (!id.is_empty() && id.len() <= MAX_SELECTION_BYTES && !id.chars().any(char::is_control)).then(|| id.to_string())
}

/// Pick the endpoint to open. A missing saved device falls back to the default.
pub fn resolve(selected_id: Option<&str>, devices: &[AudioInputDevice]) -> ResolvedMicrophone {
    let Some(requested) = normalize_selection(selected_id) else {
        return ResolvedMicrophone::system_default();
    };
    match devices.iter().find(|device| device.id == requested) {
        Some(device) => ResolvedMicrophone {
            target_id: Some(device.id.clone()),
            status: MicrophoneSelectionStatus::Selected {
                id: device.id.clone(),
                name: device.name.clone(),
            },
        },
        None => ResolvedMicrophone {
            target_id: None,
            status: MicrophoneSelectionStatus::FallbackToDefault {
                requested_id: requested,
            },
        },
    }
}

/// Build the full state a settings surface needs from saved id and devices.
pub fn snapshot(selected_id: Option<&str>, devices: &[AudioInputDevice]) -> MicrophoneSnapshot {
    let resolved = resolve(selected_id, devices);
    let default_id = devices
        .iter()
        .find(|device| device.is_default)
        .map(|device| device.id.clone());
    let effective_id = match &resolved.status {
        MicrophoneSelectionStatus::Selected { id, .. } => Some(id.clone()),
        MicrophoneSelectionStatus::SystemDefault | MicrophoneSelectionStatus::FallbackToDefault { .. } => default_id,
    };
    MicrophoneSnapshot {
        devices: devices.to_vec(),
        selected_id: normalize_selection(selected_id),
        effective_id,
        status: resolved.status,
    }
}

/// Make duplicate friendly names distinguishable for a device picker.
pub fn disambiguate_names(devices: &mut [AudioInputDevice]) {
    let mut used = HashSet::new();
    for device in devices {
        let raw = device.name.trim();
        let base = if raw.is_empty() { FALLBACK_NAME } else { raw };
        let mut candidate = base.to_string();
        let mut suffix = 2u32;
        while !used.insert(candidate.clone()) {
            candidate = format!("{base} ({suffix})");
            suffix = suffix.saturating_add(1);
        }
        device.name = candidate;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device_id: Option<String>,
}

/// `%USERPROFILE%\.freefall\microphone.json` (override for tests/integration).
pub fn default_path() -> PathBuf {
    if let Some(path) = std::env::var_os("FREEFALL_MICROPHONE_SETTINGS_PATH") {
        return PathBuf::from(path);
    }
    HistoryStore::default_path().with_file_name("microphone.json")
}

/// Read only the saved stable device id. Missing, malformed or oversized files
/// all mean the system default.
pub fn load_selection(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let record: Record = serde_json::from_slice(&bytes).ok()?;
    if record.version != VERSION {
        return None;
    }
    normalize_selection(record.device_id.as_deref())
}

/// Persist the chosen stable device id; `None` stores the system default.
pub fn save_selection(path: &Path, device_id: Option<&str>) -> Result<Option<String>, String> {
    let selected = normalize_selection(device_id);
    let record = Record {
        version: VERSION,
        device_id: selected.clone(),
    };
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create the microphone settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&record).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| format!("could not save microphone choice: {error}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| format!("could not replace microphone choice: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("could not finish saving microphone choice: {error}"))?;
    Ok(selected)
}

/// In-memory plus file-backed microphone preference, mirroring `LiveSettings`.
pub struct MicrophoneSettings {
    path: PathBuf,
    selected: Mutex<Option<String>>,
}

impl MicrophoneSettings {
    pub fn default_path() -> PathBuf {
        default_path()
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let selected = load_selection(&path);
        Self {
            path,
            selected: Mutex::new(selected),
        }
    }

    pub fn selected_id(&self) -> Option<String> {
        self.selected.lock().unwrap_or_else(|error| error.into_inner()).clone()
    }

    /// Save an endpoint id, or `None`/blank to go back to the system default.
    pub fn select(&self, device_id: Option<&str>) -> Result<Option<String>, String> {
        let selected = save_selection(&self.path, device_id)?;
        *self.selected.lock().unwrap_or_else(|error| error.into_inner()) = selected.clone();
        Ok(selected)
    }

    pub fn snapshot(&self, devices: &[AudioInputDevice]) -> MicrophoneSnapshot {
        snapshot(self.selected_id().as_deref(), devices)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn device(id: &str, name: &str, is_default: bool) -> AudioInputDevice {
        AudioInputDevice {
            id: id.into(),
            name: name.into(),
            is_default,
        }
    }

    fn temp_path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-microphone-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("microphone.json")
    }

    #[test]
    fn absent_or_blank_selection_means_system_default() {
        let devices = [device("mic-a", "Built-in Mic", true)];
        let absent = resolve(None, &devices);
        assert_eq!(absent.target_id, None);
        assert_eq!(absent.status, MicrophoneSelectionStatus::SystemDefault);

        let blank = resolve(Some("   "), &devices);
        assert_eq!(blank.target_id, None);
        assert_eq!(blank.status, MicrophoneSelectionStatus::SystemDefault);
        let invalid = format!("mic\n{}", "x".repeat(MAX_SELECTION_BYTES));
        assert_eq!(normalize_selection(Some(&invalid)), None);
    }

    #[test]
    fn connected_selected_device_is_opened_explicitly() {
        let devices = [device("mic-a", "Built-in Mic", true), device("mic-b", "USB Mic", false)];
        let resolved = resolve(Some("mic-b"), &devices);
        assert_eq!(resolved.target_id.as_deref(), Some("mic-b"));
        assert_eq!(
            resolved.status,
            MicrophoneSelectionStatus::Selected {
                id: "mic-b".into(),
                name: "USB Mic".into(),
            }
        );
    }

    #[test]
    fn missing_selected_device_falls_back_to_system_default_and_reports_it() {
        let devices = [device("mic-a", "Built-in Mic", true)];
        let resolved = resolve(Some("mic-unplugged"), &devices);
        assert_eq!(resolved.target_id, None);
        assert_eq!(
            resolved.status,
            MicrophoneSelectionStatus::FallbackToDefault {
                requested_id: "mic-unplugged".into(),
            }
        );
        let snapshot = snapshot(Some("mic-unplugged"), &devices);
        assert_eq!(snapshot.selected_id.as_deref(), Some("mic-unplugged"));
        assert_eq!(snapshot.effective_id.as_deref(), Some("mic-a"));
        assert_eq!(snapshot.status, resolved.status);
    }

    #[test]
    fn snapshot_reports_the_effective_endpoint_for_each_state() {
        let devices = [device("mic-a", "Built-in Mic", true), device("mic-b", "USB Mic", false)];
        let default = snapshot(None, &devices);
        assert_eq!(default.effective_id.as_deref(), Some("mic-a"));
        assert_eq!(default.status, MicrophoneSelectionStatus::SystemDefault);

        let selected = snapshot(Some("mic-b"), &devices);
        assert_eq!(selected.effective_id.as_deref(), Some("mic-b"));
        let json = serde_json::to_value(selected).unwrap();
        assert_eq!(json["selectedId"], "mic-b");
        assert_eq!(json["effectiveId"], "mic-b");
        assert_eq!(json["devices"][0]["isDefault"], true);
    }

    #[test]
    fn duplicate_device_names_are_disambiguated() {
        let mut devices = vec![
            device("mic-a", "USB Mic", false),
            device("mic-b", "USB Mic", false),
            device("mic-c", "USB Mic (2)", false),
            device("mic-d", "  ", false),
            device("mic-e", "", false),
        ];
        disambiguate_names(&mut devices);
        assert_eq!(devices[0].name, "USB Mic");
        assert_eq!(devices[1].name, "USB Mic (2)");
        assert_eq!(devices[2].name, "USB Mic (2) (2)");
        let names: HashSet<&str> = devices.iter().map(|device| device.name.as_str()).collect();
        assert_eq!(names.len(), devices.len());
        assert_eq!(devices[3].name, "Microphone");
        assert_eq!(devices[4].name, "Microphone (2)");
    }

    #[test]
    fn settings_file_persists_only_the_device_id_and_defaults_to_system_default() {
        let path = temp_path();
        assert_eq!(load_selection(&path), None);

        assert_eq!(save_selection(&path, Some(" mic-b ")).unwrap(), Some("mic-b".into()));
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let object = json.as_object().unwrap();
        assert_eq!(object.len(), 2);
        assert_eq!(object.get("version").and_then(|value| value.as_u64()), Some(1));
        assert_eq!(object.get("device_id").and_then(|value| value.as_str()), Some("mic-b"));
        assert_eq!(load_selection(&path), Some("mic-b".into()));

        assert_eq!(save_selection(&path, None).unwrap(), None);
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(json.get("device_id").is_none());
        assert_eq!(load_selection(&path), None);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn invalid_or_oversized_settings_fall_back_to_system_default() {
        let path = temp_path();
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent).unwrap();

        fs::write(&path, b"not json").unwrap();
        assert_eq!(load_selection(&path), None);

        fs::write(&path, br#"{"version":2,"device_id":"mic-a"}"#).unwrap();
        assert_eq!(load_selection(&path), None);

        let huge = vec![b'x'; (MAX_FILE_BYTES + 1) as usize];
        fs::write(&path, huge).unwrap();
        assert_eq!(load_selection(&path), None);
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn settings_wrapper_round_trips_and_clears_the_choice() {
        let path = temp_path();
        let settings = MicrophoneSettings::load(&path);
        assert_eq!(settings.selected_id(), None);

        settings.select(Some("mic-b")).unwrap();
        let reloaded = MicrophoneSettings::load(&path);
        assert_eq!(reloaded.selected_id().as_deref(), Some("mic-b"));
        let devices = [device("mic-a", "Built-in Mic", true), device("mic-b", "USB Mic", false)];
        assert_eq!(
            reloaded.snapshot(&devices).status,
            MicrophoneSelectionStatus::Selected {
                id: "mic-b".into(),
                name: "USB Mic".into(),
            }
        );

        reloaded.select(Some("  ")).unwrap();
        assert_eq!(reloaded.selected_id(), None);
        assert_eq!(MicrophoneSettings::load(&path).selected_id(), None);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
