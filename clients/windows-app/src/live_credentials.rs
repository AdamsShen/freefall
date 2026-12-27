use serde::Serialize;

use crate::live_settings::LiveProvider;

const MAX_API_KEY_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LiveKeyStatus {
    pub gemini: bool,
    pub openai: bool,
    pub qwen: bool,
}

fn credential_target(provider: LiveProvider) -> &'static str {
    match provider {
        LiveProvider::GeminiLive => "Freefall/gemini-live-api-key",
        LiveProvider::OpenAiRealtime => "Freefall/openai-live-api-key",
        LiveProvider::QwenOmni => "Freefall/qwen-live-api-key",
    }
}

fn environment_name(provider: LiveProvider) -> &'static str {
    match provider {
        LiveProvider::GeminiLive => "FREEFALL_APP_LIVE_GEMINI_API_KEY",
        LiveProvider::OpenAiRealtime => "FREEFALL_APP_LIVE_OPENAI_API_KEY",
        LiveProvider::QwenOmni => "FREEFALL_APP_LIVE_DASHSCOPE_API_KEY",
    }
}

fn provider_label(provider: LiveProvider) -> &'static str {
    match provider {
        LiveProvider::GeminiLive => "Gemini",
        LiveProvider::OpenAiRealtime => "OpenAI",
        LiveProvider::QwenOmni => "Qwen",
    }
}

pub fn status() -> LiveKeyStatus {
    LiveKeyStatus {
        gemini: has(LiveProvider::GeminiLive),
        openai: has(LiveProvider::OpenAiRealtime),
        qwen: has(LiveProvider::QwenOmni),
    }
}

pub fn save(provider: LiveProvider, api_key: &str) -> Result<(), String> {
    let api_key = validate_api_key(provider, api_key)?;
    #[cfg(windows)]
    {
        write_secret(credential_target(provider), &api_key)
    }
    #[cfg(not(windows))]
    {
        let _ = api_key;
        Err("Windows Credential Manager is only available on Windows".into())
    }
}

pub fn has(provider: LiveProvider) -> bool {
    #[cfg(windows)]
    {
        read_secret(credential_target(provider))
            .ok()
            .flatten()
            .and_then(|key| validate_api_key(provider, &key).ok())
            .is_some()
    }
    #[cfg(not(windows))]
    {
        let _ = provider;
        false
    }
}

pub fn clear(provider: LiveProvider) -> Result<(), String> {
    #[cfg(windows)]
    {
        delete_secret(credential_target(provider))
    }
    #[cfg(not(windows))]
    {
        let _ = provider;
        Ok(())
    }
}

pub fn runtime_environment() -> Vec<(String, String)> {
    let mut values = Vec::new();
    for provider in [
        LiveProvider::GeminiLive,
        LiveProvider::OpenAiRealtime,
        LiveProvider::QwenOmni,
    ] {
        #[cfg(windows)]
        {
            if let Some(key) = read_secret(credential_target(provider))
                .ok()
                .flatten()
                .and_then(|key| validate_api_key(provider, &key).ok())
            {
                values.push((environment_name(provider).to_string(), key));
            }
        }
        #[cfg(not(windows))]
        {
            let _ = provider;
        }
    }
    values
}

fn validate_api_key(provider: LiveProvider, api_key: &str) -> Result<String, String> {
    if api_key.is_empty() {
        return Err(format!("{} API key cannot be empty", provider_label(provider)));
    }
    if api_key.len() > MAX_API_KEY_BYTES
        || api_key
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(format!("{} API key format is invalid", provider_label(provider)));
    }
    Ok(api_key.to_string())
}

#[cfg(windows)]
fn write_secret(target: &str, secret: &str) -> Result<(), String> {
    crate::credentials::write_secret(target, secret)
}

#[cfg(windows)]
fn read_secret(target: &str) -> Result<Option<String>, String> {
    crate::credentials::read_secret(target)
}

#[cfg(windows)]
fn delete_secret(target: &str) -> Result<(), String> {
    crate::credentials::delete_secret(target)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn test_target() -> String {
        format!(
            "Freefall/test/live-{}-{}",
            std::process::id(),
            AtomicU64::new(0).fetch_add(1, Ordering::SeqCst)
        )
    }

    #[test]
    fn live_keys_round_trip_and_clear_through_windows_credential_manager() {
        let target = test_target();
        write_secret(&target, "AIza-test-value").unwrap();
        assert_eq!(read_secret(&target).unwrap().as_deref(), Some("AIza-test-value"));
        delete_secret(&target).unwrap();
        assert_eq!(read_secret(&target).unwrap(), None);
        delete_secret(&target).unwrap();
    }

    #[test]
    fn live_keys_are_bounded_and_reject_empty_whitespace_and_controls() {
        for provider in [
            LiveProvider::GeminiLive,
            LiveProvider::OpenAiRealtime,
            LiveProvider::QwenOmni,
        ] {
            assert_eq!(validate_api_key(provider, "valid-test-key").unwrap(), "valid-test-key");
            assert!(validate_api_key(provider, "").is_err());
            assert!(validate_api_key(provider, " leading").is_err());
            assert!(validate_api_key(provider, "trailing ").is_err());
            assert!(validate_api_key(provider, "with space").is_err());
            assert!(validate_api_key(provider, "with\r\ncontrol").is_err());
            assert!(validate_api_key(provider, &"x".repeat(513)).is_err());
        }
    }

    #[test]
    fn providers_use_separate_credential_slots_and_environment_names() {
        let targets: Vec<_> = [
            LiveProvider::GeminiLive,
            LiveProvider::OpenAiRealtime,
            LiveProvider::QwenOmni,
        ]
        .into_iter()
        .map(credential_target)
        .collect();
        assert_eq!(targets.len(), 3);
        assert_ne!(targets[0], targets[1]);
        assert_ne!(targets[1], targets[2]);
        assert_eq!(
            environment_name(LiveProvider::GeminiLive),
            "FREEFALL_APP_LIVE_GEMINI_API_KEY"
        );
        assert_eq!(
            environment_name(LiveProvider::OpenAiRealtime),
            "FREEFALL_APP_LIVE_OPENAI_API_KEY"
        );
        assert_eq!(
            environment_name(LiveProvider::QwenOmni),
            "FREEFALL_APP_LIVE_DASHSCOPE_API_KEY"
        );
    }
}
