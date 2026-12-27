use crate::stt_settings::{SttKeyStatus, SttProvider};

const MAX_API_KEY_BYTES: usize = 512;

fn credential_target(provider: SttProvider) -> &'static str {
    match provider {
        SttProvider::OpenAi => "Freefall/stt-openai-api-key",
        SttProvider::Gemini => "Freefall/stt-gemini-api-key",
        SttProvider::DeepSeek => "Freefall/stt-deepseek-api-key",
    }
}

fn environment_name(provider: SttProvider) -> &'static str {
    match provider {
        SttProvider::OpenAi => "FREEFALL_APP_STT_OPENAI_API_KEY",
        SttProvider::Gemini => "FREEFALL_APP_STT_GEMINI_API_KEY",
        SttProvider::DeepSeek => "FREEFALL_APP_STT_DEEPSEEK_API_KEY",
    }
}

fn provider_label(provider: SttProvider) -> &'static str {
    match provider {
        SttProvider::OpenAi => "OpenAI",
        SttProvider::Gemini => "Gemini",
        SttProvider::DeepSeek => "DeepSeek",
    }
}

pub fn status() -> SttKeyStatus {
    SttKeyStatus {
        openai: has(SttProvider::OpenAi),
        gemini: has(SttProvider::Gemini),
        deepseek: has(SttProvider::DeepSeek),
    }
}

pub fn save(provider: SttProvider, api_key: &str) -> Result<(), String> {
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

pub fn has(provider: SttProvider) -> bool {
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

pub fn clear(provider: SttProvider) -> Result<(), String> {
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

pub fn runtime_environment(provider: SttProvider) -> Option<(String, String)> {
    #[cfg(windows)]
    {
        read_secret(credential_target(provider))
            .ok()
            .flatten()
            .and_then(|key| validate_api_key(provider, &key).ok())
            .map(|key| (environment_name(provider).to_string(), key))
    }
    #[cfg(not(windows))]
    {
        let _ = provider;
        None
    }
}

fn validate_api_key(provider: SttProvider, api_key: &str) -> Result<String, String> {
    if api_key.is_empty() {
        return Err(format!(
            "{} speech-to-text API key cannot be empty",
            provider_label(provider)
        ));
    }
    if api_key.len() > MAX_API_KEY_BYTES
        || api_key
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(format!(
            "{} speech-to-text API key format is invalid",
            provider_label(provider)
        ));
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
            "Freefall/test/stt-{}-{}",
            std::process::id(),
            AtomicU64::new(0).fetch_add(1, Ordering::SeqCst)
        )
    }

    #[test]
    fn stt_keys_round_trip_and_clear_through_windows_credential_manager() {
        let target = test_target();
        write_secret(&target, "sk-test-value").unwrap();
        assert_eq!(read_secret(&target).unwrap().as_deref(), Some("sk-test-value"));
        delete_secret(&target).unwrap();
        assert_eq!(read_secret(&target).unwrap(), None);
        delete_secret(&target).unwrap();
    }

    #[test]
    fn stt_keys_are_bounded_and_reject_whitespace_and_controls() {
        for provider in [SttProvider::OpenAi, SttProvider::Gemini, SttProvider::DeepSeek] {
            assert!(validate_api_key(provider, "valid-test-key").is_ok());
            assert!(validate_api_key(provider, "").is_err());
            assert!(validate_api_key(provider, " leading").is_err());
            assert!(validate_api_key(provider, "trailing ").is_err());
            assert!(validate_api_key(provider, "with\r\ncontrol").is_err());
            assert!(validate_api_key(provider, &"x".repeat(513)).is_err());
        }
    }

    #[test]
    fn stt_providers_use_separate_slots_and_environment_names() {
        let providers = [SttProvider::OpenAi, SttProvider::Gemini, SttProvider::DeepSeek];
        let targets: Vec<_> = providers.into_iter().map(credential_target).collect();
        assert_ne!(targets[0], targets[1]);
        assert_ne!(targets[1], targets[2]);
        assert_eq!(environment_name(providers[0]), "FREEFALL_APP_STT_OPENAI_API_KEY");
        assert_eq!(environment_name(providers[1]), "FREEFALL_APP_STT_GEMINI_API_KEY");
        assert_eq!(environment_name(providers[2]), "FREEFALL_APP_STT_DEEPSEEK_API_KEY");
    }
}
