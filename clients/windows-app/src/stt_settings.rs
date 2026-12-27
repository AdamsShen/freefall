use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;
use crate::local_stt::LocalSpeechSnapshot;
use crate::stt_credentials;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;
const LANGUAGES: &[&str] = &["", "en", "es", "fr", "de", "pt", "ar", "hi", "zh", "ja", "ko", "ru"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttMode {
    Off,
    Cloud,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SttProvider {
    #[serde(rename = "openai")]
    OpenAi,
    #[serde(rename = "gemini")]
    Gemini,
    #[serde(rename = "deepseek")]
    DeepSeek,
}

impl SttProvider {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "openai" | "open_ai" => Ok(Self::OpenAi),
            "gemini" | "google" => Ok(Self::Gemini),
            "deepseek" | "deep_seek" => Ok(Self::DeepSeek),
            _ => Err("unknown speech-to-text provider".into()),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Gemini => "gemini",
            Self::DeepSeek => "deepseek",
        }
    }

    pub fn brain_spec(self) -> &'static str {
        match self {
            Self::OpenAi => "openai:gpt-4o-mini-transcribe",
            Self::Gemini => "gemini:gemini-3.5-flash-lite",
            Self::DeepSeek => "deepseek:asr",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttSettings {
    pub mode: SttMode,
    pub provider: SttProvider,
    pub language: String,
    #[serde(default = "default_local_model")]
    pub local_model: String,
}

fn default_local_model() -> String {
    crate::local_stt::DEFAULT_MODEL.to_string()
}

impl Default for SttSettings {
    fn default() -> Self {
        Self {
            mode: SttMode::Off,
            provider: SttProvider::OpenAi,
            language: String::new(),
            local_model: default_local_model(),
        }
    }
}

impl SttSettings {
    pub fn normalize(mut self) -> Result<Self, String> {
        self.language = normalize_language(&self.language)?;
        if !crate::local_stt::is_known_model(&self.local_model) {
            self.local_model = default_local_model();
        }
        Ok(self)
    }

    pub fn brain_spec(&self) -> &'static str {
        match self.mode {
            SttMode::Off => "off",
            SttMode::Cloud => self.provider.brain_spec(),
            SttMode::Local => crate::local_stt::model_spec(&self.local_model).unwrap_or("off"),
        }
    }

    pub fn cloud_provider(&self) -> Option<SttProvider> {
        (self.mode == SttMode::Cloud).then_some(self.provider)
    }

    pub fn blocks_live(&self) -> bool {
        self.mode == SttMode::Local
    }

    pub fn runtime_environment(&self) -> Vec<(String, String)> {
        vec![
            ("FREEFALL_STT".into(), self.brain_spec().into()),
            ("FREEFALL_STT_LANGUAGE".into(), self.language.clone()),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SttKeyStatus {
    pub openai: bool,
    pub gemini: bool,
    pub deepseek: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SttSettingsStatus {
    pub settings: SttSettings,
    pub keys: SttKeyStatus,
    pub local_available: bool,
    pub managed_brain_only: bool,
    pub local: LocalSpeechSnapshot,
}

impl SttSettingsStatus {
    pub fn for_settings(settings: SttSettings, local: LocalSpeechSnapshot) -> Self {
        Self {
            settings,
            keys: stt_credentials::status(),
            local_available: local.available,
            managed_brain_only: true,
            local,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    version: u32,
    settings: SttSettings,
}

pub struct SttSettingsStore {
    path: PathBuf,
    current: Mutex<SttSettings>,
}

impl SttSettingsStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_STT_SETTINGS_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("stt-settings.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let current = read(&path).unwrap_or_default();
        Self {
            path,
            current: Mutex::new(current),
        }
    }

    pub fn current(&self) -> SttSettings {
        self.current.lock().unwrap_or_else(|error| error.into_inner()).clone()
    }

    pub fn save(&self, settings: SttSettings) -> Result<SttSettings, String> {
        let settings = settings.normalize()?;
        write(&self.path, &settings)?;
        *self.current.lock().unwrap_or_else(|error| error.into_inner()) = settings.clone();
        Ok(settings)
    }
}

pub fn normalize_language(value: &str) -> Result<String, String> {
    let raw = value.trim().to_ascii_lowercase().replace('_', "-");
    let base = match raw.as_str() {
        "" | "auto" | "detect" => "",
        _ => raw.split('-').next().unwrap_or_default(),
    };
    if LANGUAGES.contains(&base) {
        Ok(base.into())
    } else {
        Err("unsupported speech-to-text language".into())
    }
}

fn read(path: &Path) -> Option<SttSettings> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let record: Record = serde_json::from_slice(&bytes).ok()?;
    (record.version == VERSION)
        .then(|| record.settings.normalize().ok())
        .flatten()
}

fn write(path: &Path, settings: &SttSettings) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create the speech-to-text settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        settings: settings.clone(),
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| format!("could not save speech-to-text settings: {error}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| format!("could not replace speech-to-text settings: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("could not finish saving speech-to-text settings: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-stt-settings-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("stt-settings.json")
    }

    #[test]
    fn off_is_the_safe_default_and_round_trips_without_keys() {
        let path = path();
        let store = SttSettingsStore::load(&path);
        assert_eq!(store.current(), SttSettings::default());
        assert_eq!(store.current().brain_spec(), "off");

        let saved = store
            .save(SttSettings {
                mode: SttMode::Cloud,
                provider: SttProvider::Gemini,
                language: "pt-BR".into(),
                local_model: default_local_model(),
            })
            .unwrap();
        assert_eq!(saved.language, "pt");
        assert_eq!(saved.brain_spec(), "gemini:gemini-3.5-flash-lite");
        assert_eq!(SttSettingsStore::load(&path).current(), saved);
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("apiKey"));
        assert!(!text.contains("api_key"));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn language_validation_accepts_only_the_offered_codes() {
        assert_eq!(normalize_language("").unwrap(), "");
        assert_eq!(normalize_language("AUTO").unwrap(), "");
        assert_eq!(normalize_language("zh-CN").unwrap(), "zh");
        assert!(normalize_language("xx").is_err());
        assert!(normalize_language("en\nFREEFALL_STT=off").is_err());
    }

    #[test]
    fn each_cloud_provider_has_an_explicit_brain_spec_and_runtime_environment() {
        for provider in [SttProvider::OpenAi, SttProvider::Gemini, SttProvider::DeepSeek] {
            let settings = SttSettings {
                mode: SttMode::Cloud,
                provider,
                language: "fr".into(),
                local_model: default_local_model(),
            };
            let env = settings.runtime_environment();
            assert!(env.contains(&("FREEFALL_STT".into(), provider.brain_spec().into())));
            assert!(env.contains(&("FREEFALL_STT_LANGUAGE".into(), "fr".into())));
            assert_eq!(settings.cloud_provider(), Some(provider));
        }
    }

    #[test]
    fn local_mode_uses_a_validated_model_spec_and_never_selects_a_cloud_provider() {
        let settings = SttSettings {
            mode: SttMode::Local,
            provider: SttProvider::Gemini,
            language: "zh".into(),
            local_model: "whisper:small".into(),
        }
        .normalize()
        .unwrap();
        assert_eq!(settings.brain_spec(), "whisper:small");
        assert_eq!(settings.cloud_provider(), None);
        assert!(settings.blocks_live());
        let invalid = SttSettings {
            local_model: "../escape".into(),
            ..settings
        }
        .normalize()
        .unwrap();
        assert_eq!(invalid.local_model, "parakeet:v3");
    }
}
