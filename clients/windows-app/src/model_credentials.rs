use serde::Serialize;

use crate::model_settings::ModelProvider;

const MAX_API_KEY_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModelKeyStatuses {
    pub openrouter: bool,
    pub openai: bool,
    pub anthropic: bool,
    pub gemini: bool,
    pub deepseek: bool,
    pub local: bool,
}

pub fn status() -> ModelKeyStatuses {
    ModelKeyStatuses {
        openrouter: has(ModelProvider::OpenRouter),
        openai: has(ModelProvider::OpenAi),
        anthropic: has(ModelProvider::Anthropic),
        gemini: has(ModelProvider::Gemini),
        deepseek: has(ModelProvider::DeepSeek),
        local: true,
    }
}

pub fn save(provider: ModelProvider, api_key: &str) -> Result<(), String> {
    let Some(environment) = provider.key_environment() else {
        return Err("the local provider does not use an API key".into());
    };
    let api_key = validate(environment, api_key)?;
    #[cfg(windows)]
    {
        crate::credentials::write_secret(target(provider), &api_key)
    }
    #[cfg(not(windows))]
    {
        let _ = api_key;
        Err("Windows Credential Manager is only available on Windows".into())
    }
}

pub fn has(provider: ModelProvider) -> bool {
    if provider.key_environment().is_none() {
        return true;
    }
    #[cfg(windows)]
    {
        crate::credentials::read_secret(target(provider))
            .ok()
            .flatten()
            .and_then(|key| validate(provider.key_environment().unwrap_or_default(), &key).ok())
            .is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn clear(provider: ModelProvider) -> Result<(), String> {
    if provider.key_environment().is_none() {
        return Ok(());
    }
    #[cfg(windows)]
    {
        crate::credentials::delete_secret(target(provider))
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

pub fn runtime_environment(provider: ModelProvider) -> Vec<(String, String)> {
    let Some(environment) = provider.key_environment() else {
        return Vec::new();
    };
    #[cfg(windows)]
    {
        crate::credentials::read_secret(target(provider))
            .ok()
            .flatten()
            .and_then(|key| validate(environment, &key).ok())
            .map(|key| vec![(environment.to_string(), key)])
            .unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        let _ = environment;
        Vec::new()
    }
}

fn target(provider: ModelProvider) -> &'static str {
    match provider {
        ModelProvider::OpenRouter => "Freefall/model-provider/openrouter-api-key",
        ModelProvider::OpenAi => "Freefall/model-provider/openai-api-key",
        ModelProvider::Anthropic => "Freefall/model-provider/anthropic-api-key",
        ModelProvider::Gemini => "Freefall/model-provider/gemini-api-key",
        ModelProvider::DeepSeek => "Freefall/model-provider/deepseek-api-key",
        ModelProvider::ChatGpt => "Freefall/model-provider/chatgpt-no-key",
        ModelProvider::Local => "Freefall/model-provider/local-no-key",
        ModelProvider::Magpie => "Freefall/model-provider/magpie-no-key",
        ModelProvider::Demo => "Freefall/model-provider/demo-no-key",
    }
}

fn validate(environment: &str, api_key: &str) -> Result<String, String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err(format!("{environment} cannot be empty"));
    }
    if api_key.len() > MAX_API_KEY_BYTES
        || api_key
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(format!("{environment} format is invalid"));
    }
    Ok(api_key.to_string())
}

pub(crate) fn validate_api_key(provider: ModelProvider, api_key: &str) -> Result<String, String> {
    let Some(environment) = provider.key_environment() else {
        return Err("this provider does not use an API key".into());
    };
    validate(environment, api_key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_reject_empty_multiline_and_oversized_values() {
        assert!(validate("OPENAI_API_KEY", "").is_err());
        assert!(validate("OPENAI_API_KEY", "line\r\nbreak").is_err());
        assert!(validate("OPENAI_API_KEY", &"x".repeat(513)).is_err());
        assert_eq!(validate("OPENAI_API_KEY", "  test-key  ").unwrap(), "test-key");
    }

    #[test]
    fn only_selected_provider_credentials_are_exported_to_the_brain() {
        assert!(runtime_environment(ModelProvider::Local).is_empty());
    }
}
