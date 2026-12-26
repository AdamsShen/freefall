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
        LiveProvider::GeminiLive => "GEMINI_API_KEY",
        LiveProvider::OpenAiRealtime => "OPENAI_API_KEY",
        LiveProvider::QwenOmni => "DASHSCOPE_API_KEY",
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
    use windows::Win32::Security::Credentials::{
        CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
    };
    use windows::core::PWSTR;

    let mut target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let mut blob = secret.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    let result = unsafe { CredWriteW(&credential, 0) };
    blob.fill(0);
    target.fill(0);
    result.map_err(|error| format!("Windows Credential Manager save failed: {error}"))
}

#[cfg(windows)]
fn read_secret(target: &str) -> Result<Option<String>, String> {
    use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredFree, CredReadW};
    use windows::core::PCWSTR;

    let target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let mut credential = std::ptr::null_mut();
    if unsafe { CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0), &mut credential) }.is_err() {
        return Ok(None);
    }
    if credential.is_null() {
        return Ok(None);
    }
    let mut secret = unsafe {
        let blob = std::slice::from_raw_parts((*credential).CredentialBlob, (*credential).CredentialBlobSize as usize);
        blob.to_vec()
    };
    unsafe {
        CredFree(credential.cast());
    }
    let decoded = String::from_utf8(secret.clone()).ok();
    secret.fill(0);
    Ok(decoded.filter(|value| !value.is_empty()))
}

#[cfg(windows)]
fn delete_secret(target: &str) -> Result<(), String> {
    use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
    use windows::core::PCWSTR;

    let target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0)) } {
        Ok(()) => Ok(()),
        Err(_) if read_secret_blob(&target).is_none() => Ok(()),
        Err(error) => Err(format!("Windows Credential Manager clear failed: {error}")),
    }
}

#[cfg(windows)]
fn read_secret_blob(target: &[u16]) -> Option<Vec<u8>> {
    use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW};
    use windows::core::PCWSTR;

    let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
    if unsafe { CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0), &mut credential) }.is_err() {
        return None;
    }
    if credential.is_null() {
        return None;
    }
    let blob = unsafe {
        let value = std::slice::from_raw_parts((*credential).CredentialBlob, (*credential).CredentialBlobSize as usize)
            .to_vec();
        CredFree(credential.cast());
        value
    };
    Some(blob)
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
        assert_eq!(environment_name(LiveProvider::GeminiLive), "GEMINI_API_KEY");
        assert_eq!(environment_name(LiveProvider::OpenAiRealtime), "OPENAI_API_KEY");
        assert_eq!(environment_name(LiveProvider::QwenOmni), "DASHSCOPE_API_KEY");
    }
}
