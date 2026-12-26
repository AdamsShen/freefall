use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveProvider {
    GeminiLive,
    OpenAiRealtime,
    QwenOmni,
}

impl Default for LiveProvider {
    fn default() -> Self {
        Self::GeminiLive
    }
}

impl LiveProvider {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "gemini_live" | "gemini-live" | "gemini" => Ok(Self::GeminiLive),
            "openai_realtime" | "openai-realtime" | "openai" => Ok(Self::OpenAiRealtime),
            "qwen_omni" | "qwen-omni" | "qwen" | "dashscope" => Ok(Self::QwenOmni),
            _ => Err("unknown Live provider".into()),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::GeminiLive => "gemini_live",
            Self::OpenAiRealtime => "openai_realtime",
            Self::QwenOmni => "qwen_omni",
        }
    }

    pub fn brain_spec(self) -> &'static str {
        match self {
            Self::GeminiLive => "gemini-live:gemini-live-1",
            Self::OpenAiRealtime => "openai-realtime:gpt-realtime-2.1",
            Self::QwenOmni => "qwen:qwen3.8-omni-flash-realtime",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    version: u32,
    provider: LiveProvider,
}

pub struct LiveSettings {
    path: PathBuf,
    selected: Mutex<LiveProvider>,
}

impl LiveSettings {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_LIVE_SETTINGS_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("live-settings.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let provider = read(&path).unwrap_or_default();
        Self {
            path,
            selected: Mutex::new(provider),
        }
    }

    pub fn selected(&self) -> LiveProvider {
        *self.selected.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn select(&self, provider: LiveProvider) -> Result<LiveProvider, String> {
        write(&self.path, provider)?;
        *self.selected.lock().unwrap_or_else(|error| error.into_inner()) = provider;
        Ok(provider)
    }
}

fn read(path: &Path) -> Option<LiveProvider> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let record: Record = serde_json::from_slice(&bytes).ok()?;
    (record.version == VERSION).then_some(record.provider)
}

fn write(path: &Path, provider: LiveProvider) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the Live settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        provider,
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| format!("could not save Live provider: {error}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| format!("could not replace Live provider: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("could not finish saving Live provider: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-live-settings-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join("live-settings.json")
    }

    #[test]
    fn provider_round_trips_and_has_a_stable_brain_spec() {
        for provider in [
            LiveProvider::GeminiLive,
            LiveProvider::OpenAiRealtime,
            LiveProvider::QwenOmni,
        ] {
            assert_eq!(LiveProvider::parse(provider.as_str()).unwrap(), provider);
            assert!(provider.brain_spec().contains(':'));
        }
        assert_eq!(LiveProvider::parse("openai").unwrap(), LiveProvider::OpenAiRealtime);
        assert!(LiveProvider::parse("other").is_err());
    }

    #[test]
    fn one_provider_is_selected_and_restored_without_storing_keys() {
        let path = path();
        let settings = LiveSettings::load(&path);
        assert_eq!(settings.selected(), LiveProvider::GeminiLive);
        settings.select(LiveProvider::OpenAiRealtime).unwrap();
        assert_eq!(settings.selected(), LiveProvider::OpenAiRealtime);
        let restored = LiveSettings::load(&path);
        assert_eq!(restored.selected(), LiveProvider::OpenAiRealtime);
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("apiKey"));
        assert!(!text.contains("api_key"));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn malformed_settings_fall_back_to_gemini() {
        let path = path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"not json").unwrap();
        assert_eq!(LiveSettings::load(&path).selected(), LiveProvider::GeminiLive);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
