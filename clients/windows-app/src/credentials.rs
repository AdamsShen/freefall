const OPENAI_SPEECH_TARGET: &str = "Freefall/openai-speech-api-key";

pub fn validate_api_key(api_key: &str) -> Result<String, String> {
    if api_key.chars().any(char::is_control) {
        return Err("API key format is invalid".into());
    }
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("API key cannot be empty".into());
    }
    if api_key.len() > 512 {
        return Err("API key format is invalid".into());
    }
    Ok(api_key.to_string())
}

pub fn save_openai_key(api_key: &str) -> Result<(), String> {
    let api_key = validate_api_key(api_key)?;
    #[cfg(windows)]
    {
        write_secret(OPENAI_SPEECH_TARGET, &api_key)
    }
    #[cfg(not(windows))]
    {
        let _ = api_key;
        Err("Windows Credential Manager is only available on Windows".into())
    }
}

pub fn load_openai_key() -> Option<String> {
    #[cfg(windows)]
    {
        read_secret(OPENAI_SPEECH_TARGET)
            .ok()
            .flatten()
            .and_then(|key| validate_api_key(&key).ok())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn clear_openai_key() -> Result<(), String> {
    #[cfg(windows)]
    {
        delete_secret(OPENAI_SPEECH_TARGET)
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

#[cfg(windows)]
pub(crate) fn write_secret(target: &str, secret: &str) -> Result<(), String> {
    use windows::Win32::Security::Credentials::{
        CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
    };
    use windows::core::PWSTR;

    let _guard = credential_io();
    let target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let mut blob = secret.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_ptr() as *mut u16),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    let result = unsafe { CredWriteW(&credential, 0) };
    blob.fill(0);
    result.map_err(|error| format!("Windows Credential Manager save failed: {error}"))?;
    for _ in 0..20 {
        if read_secret_target(&target).as_deref() == Some(secret.as_bytes()) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err("Windows Credential Manager did not confirm the saved key".into())
}

#[cfg(windows)]
pub(crate) fn read_secret(target: &str) -> Result<Option<String>, String> {
    use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredFree, CredReadW};
    use windows::core::PCWSTR;

    let _guard = credential_io();
    let target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let mut credential = std::ptr::null_mut();
    if unsafe { CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0), &mut credential) }.is_err() {
        return Ok(None);
    }
    if credential.is_null() {
        return Ok(None);
    }
    let secret = unsafe {
        let blob = std::slice::from_raw_parts((*credential).CredentialBlob, (*credential).CredentialBlobSize as usize);
        String::from_utf8(blob.to_vec()).ok()
    };
    unsafe {
        CredFree(credential.cast());
    }
    Ok(secret.filter(|value| !value.is_empty()))
}

#[cfg(windows)]
pub(crate) fn delete_secret(target: &str) -> Result<(), String> {
    use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
    use windows::core::PCWSTR;

    let _guard = credential_io();
    let target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0)) } {
        Ok(()) => settle_deleted(&target),
        Err(_) if read_secret_target(&target).is_none() => Ok(()),
        Err(error) => Err(format!("Windows Credential Manager clear failed: {error}")),
    }
}

#[cfg(windows)]
fn credential_io() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(windows)]
fn settle_deleted(target: &[u16]) -> Result<(), String> {
    for _ in 0..20 {
        if read_secret_target(target).is_none() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err("Windows Credential Manager still reports the cleared key".into())
}

#[cfg(windows)]
fn read_secret_target(target: &[u16]) -> Option<Vec<u8>> {
    use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredFree, CredReadW};
    use windows::core::PCWSTR;

    let mut credential = std::ptr::null_mut();
    unsafe {
        CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0), &mut credential).ok()?;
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

    #[test]
    fn provider_scoped_secret_round_trips_and_clears() {
        let target = format!(
            "Freefall/test/openai-speech-{}-{}",
            std::process::id(),
            AtomicU64::new(0).fetch_add(1, Ordering::SeqCst)
        );
        write_secret(&target, "credential-test-value").unwrap();
        assert_eq!(read_secret(&target).unwrap().as_deref(), Some("credential-test-value"));
        delete_secret(&target).unwrap();
        assert_eq!(read_secret(&target).unwrap(), None);
        delete_secret(&target).unwrap();
    }

    #[test]
    fn api_keys_are_bounded_and_never_trimmed_into_control_characters() {
        assert_eq!(validate_api_key("  test-key  ").unwrap(), "test-key");
        assert!(validate_api_key("").is_err());
        assert!(validate_api_key("line\r\nbreak").is_err());
        assert!(validate_api_key(&"x".repeat(513)).is_err());
    }
}
