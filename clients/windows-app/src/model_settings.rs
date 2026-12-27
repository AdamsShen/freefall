use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 16 * 1024;
pub const BRAIN_PROVIDER_ENV: &str = "FREEFALL_APP_PROVIDER";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelProvider {
    #[default]
    OpenRouter,
    OpenAi,
    Anthropic,
    Gemini,
    DeepSeek,
    ChatGpt,
    Local,
    Magpie,
    Demo,
}

impl ModelProvider {
    pub const ALL: [Self; 8] = [
        Self::OpenRouter,
        Self::OpenAi,
        Self::Anthropic,
        Self::Gemini,
        Self::DeepSeek,
        Self::ChatGpt,
        Self::Local,
        Self::Demo,
    ];

    pub fn parse(value: &str) -> Result<Self, String> {
        let normalized = value.trim().to_ascii_lowercase().replace('-', "_");
        match normalized.as_str() {
            "openrouter" | "open_router" => Ok(Self::OpenRouter),
            "openai" => Ok(Self::OpenAi),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            "deepseek" => Ok(Self::DeepSeek),
            "chatgpt" | "codex" | "chat_gpt" => Ok(Self::ChatGpt),
            "local" | "ollama" => Ok(Self::Local),
            "magpie" => Ok(Self::Magpie),
            "demo" | "fake" | "fake_demo" => Ok(Self::Demo),
            _ => Err("unknown model provider".into()),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::DeepSeek => "deepseek",
            Self::ChatGpt => "chatgpt",
            Self::Local => "local",
            Self::Magpie => "magpie",
            Self::Demo => "demo",
        }
    }

    pub fn vendor(self) -> &'static str {
        match self {
            Self::Local => "ollama",
            Self::Magpie => "openai-compatible",
            Self::Demo => "fake",
            other => other.as_str(),
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::OpenRouter => "anthropic/claude-haiku-5.5",
            Self::OpenAi => "gpt-6-luna",
            Self::Anthropic => "claude-haiku-5-5",
            Self::Gemini => "gemini-3.1-flash-lite",
            Self::DeepSeek => "deepseek-flash",
            Self::ChatGpt => "default",
            Self::Local => "qwen3-vl:4b-instruct",
            Self::Magpie => "",
            Self::Demo => "demo",
        }
    }

    pub fn key_environment(self) -> Option<&'static str> {
        match self {
            Self::OpenRouter => Some("OPENROUTER_API_KEY"),
            Self::OpenAi => Some("OPENAI_API_KEY"),
            Self::Anthropic => Some("ANTHROPIC_API_KEY"),
            Self::Gemini => Some("GEMINI_API_KEY"),
            Self::DeepSeek => Some("DEEPSEEK_API_KEY"),
            Self::ChatGpt | Self::Local | Self::Magpie | Self::Demo => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProviderStatus {
    pub id: String,
    pub default_model: String,
    pub key_environment: Option<String>,
    pub requires_key: bool,
    pub configured_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettingsStatus {
    pub provider: String,
    pub model: String,
    pub configured: bool,
    pub providers: Vec<ModelProviderStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    version: u32,
    provider: ModelProvider,
    model: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub provider: ModelProvider,
    pub model: String,
}

impl ModelChoice {
    pub fn spec(&self) -> String {
        format!("{}:{}", self.provider.vendor(), self.model)
    }
}

pub struct ModelSettings {
    path: PathBuf,
    selected: Mutex<Option<ModelChoice>>,
}

impl ModelSettings {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_MODEL_SETTINGS_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("model-settings.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let selected = read(&path);
        Self {
            path,
            selected: Mutex::new(selected),
        }
    }

    pub fn selected(&self) -> Option<ModelChoice> {
        self.selected.lock().unwrap_or_else(|error| error.into_inner()).clone()
    }

    pub fn select(&self, provider: &str, model: &str) -> Result<ModelChoice, String> {
        let provider = ModelProvider::parse(provider)?;
        let model = model.trim();
        if model.is_empty() || model.len() > 256 || model.chars().any(char::is_control) {
            return Err("model must be non-empty and cannot contain control characters".into());
        }
        let choice = ModelChoice {
            provider,
            model: model.to_string(),
        };
        write(
            &self.path,
            &Record {
                version: VERSION,
                provider,
                model: choice.model.clone(),
            },
        )?;
        *self.selected.lock().unwrap_or_else(|error| error.into_inner()) = Some(choice.clone());
        Ok(choice)
    }
}

fn read(path: &Path) -> Option<ModelChoice> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let record: Record = serde_json::from_slice(&bytes).ok()?;
    (record.version == VERSION
        && !record.model.is_empty()
        && record.model.len() <= 256
        && !record.model.chars().any(char::is_control))
    .then_some(ModelChoice {
        provider: record.provider,
        model: record.model,
    })
}

fn write(path: &Path, record: &Record) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create the model settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temporary, bytes).map_err(|error| format!("could not write model settings: {error}"))?;
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("could not replace model settings: {error}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(label: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-model-settings-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
            .join("settings.json")
    }

    #[test]
    fn a_saved_provider_and_model_round_trips_across_restart() {
        let path = path("roundtrip");
        let settings = ModelSettings::load(&path);
        assert_eq!(settings.selected(), None);
        let choice = settings.select("deepseek", " deepseek-flash ").unwrap();
        assert_eq!(choice.spec(), "deepseek:deepseek-flash");
        let restored = ModelSettings::load(&path).selected().unwrap();
        assert_eq!(restored, choice);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn invalid_provider_and_model_are_rejected_without_replacing_existing_choice() {
        let path = path("invalid");
        let settings = ModelSettings::load(&path);
        settings.select("local", "qwen3-vl:4b-instruct").unwrap();
        assert!(settings.select("unknown", "model").is_err());
        assert!(settings.select("openai", "line\nbreak").is_err());
        assert!(settings.select("openai", "").is_err());
        assert_eq!(
            ModelSettings::load(&path).selected().unwrap().spec(),
            "ollama:qwen3-vl:4b-instruct"
        );
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn local_provider_needs_no_key_and_cloud_providers_name_their_environment() {
        assert_eq!(ModelProvider::Local.key_environment(), None);
        assert_eq!(ModelProvider::DeepSeek.key_environment(), Some("DEEPSEEK_API_KEY"));
        assert_eq!(ModelProvider::parse("Open-Router").unwrap(), ModelProvider::OpenRouter);
    }

    #[test]
    fn demo_is_the_offline_scripted_provider_and_has_no_key_environment() {
        assert_eq!(ModelProvider::parse("demo").unwrap(), ModelProvider::Demo);
        let choice = ModelChoice {
            provider: ModelProvider::Demo,
            model: ModelProvider::Demo.default_model().into(),
        };
        assert_eq!(choice.spec(), "fake:demo");
        assert_eq!(ModelProvider::Demo.key_environment(), None);
    }

    #[test]
    fn magpie_is_a_stored_local_gateway_without_an_api_key() {
        let choice = ModelChoice {
            provider: ModelProvider::Magpie,
            model: "workbuddy/deepseek-v4.1-flash".into(),
        };
        assert_eq!(ModelProvider::parse("magpie").unwrap(), ModelProvider::Magpie);
        assert_eq!(choice.spec(), "openai-compatible:workbuddy/deepseek-v4.1-flash");
        assert_eq!(ModelProvider::Magpie.key_environment(), None);
        assert!(!ModelProvider::ALL.contains(&ModelProvider::Magpie));
    }

    #[test]
    fn model_status_uses_the_camel_case_fields_consumed_by_the_ui() {
        let provider = serde_json::to_value(ModelProviderStatus {
            id: "openai".into(),
            default_model: "gpt-test".into(),
            key_environment: Some("OPENAI_API_KEY".into()),
            requires_key: true,
            configured_key: false,
        })
        .unwrap();
        assert_eq!(provider["defaultModel"], "gpt-test");
        assert_eq!(provider["keyEnvironment"], "OPENAI_API_KEY");
        assert_eq!(provider["requiresKey"], true);
        assert_eq!(provider["configuredKey"], false);
        assert!(provider.get("requires_key").is_none());

        let status = serde_json::to_value(ModelSettingsStatus {
            provider: "openai".into(),
            model: "gpt-test".into(),
            configured: true,
            providers: vec![],
        })
        .unwrap();
        assert_eq!(status["provider"], "openai");
        assert_eq!(status["configured"], true);
    }
}
