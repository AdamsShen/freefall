const GEMINI_CREDENTIAL_TARGET: &str = "Freefall/gemini-live-api-key";
const MAX_API_KEY_BYTES: usize = 512;

pub(crate) fn save_gemini_key(api_key: &str) -> Result<(), String> {
    let api_key = validate_gemini_api_key(api_key)?;
    #[cfg(windows)]
    {
        write_secret(GEMINI_CREDENTIAL_TARGET, &api_key)
    }
    #[cfg(not(windows))]
    {
        let _ = api_key;
        Err("Windows Credential Manager is only available on Windows".into())
    }
}

pub(crate) fn has_gemini_key() -> bool {
    #[cfg(windows)]
    {
        read_secret(GEMINI_CREDENTIAL_TARGET)
            .ok()
            .flatten()
            .and_then(|key| validate_gemini_api_key(&key).ok())
            .is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(crate) fn clear_gemini_key() -> Result<(), String> {
    #[cfg(windows)]
    {
        delete_secret(GEMINI_CREDENTIAL_TARGET)
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

pub(crate) fn load_gemini_key_for_runtime() -> Option<String> {
    #[cfg(windows)]
    {
        read_secret(GEMINI_CREDENTIAL_TARGET)
            .ok()
            .flatten()
            .and_then(|key| validate_gemini_api_key(&key).ok())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn validate_gemini_api_key(api_key: &str) -> Result<String, String> {
    if api_key.is_empty() {
        return Err("Gemini API key cannot be empty".into());
    }
    if api_key.len() > MAX_API_KEY_BYTES
        || api_key
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("Gemini API key format is invalid".into());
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
            "Freefall/test/gemini-live-{}-{}",
            std::process::id(),
            AtomicU64::new(0).fetch_add(1, Ordering::SeqCst)
        )
    }

    #[test]
    fn gemini_key_round_trips_and_clears_through_windows_credential_manager() {
        let target = test_target();
        write_secret(&target, "AIza-test-value").unwrap();
        assert_eq!(read_secret(&target).unwrap().as_deref(), Some("AIza-test-value"));
        delete_secret(&target).unwrap();
        assert_eq!(read_secret(&target).unwrap(), None);
        delete_secret(&target).unwrap();
    }

    #[test]
    fn gemini_keys_are_bounded_and_reject_empty_whitespace_and_controls() {
        assert_eq!(validate_gemini_api_key("AIza-test").unwrap(), "AIza-test");
        assert!(validate_gemini_api_key("").is_err());
        assert!(validate_gemini_api_key(" AIza-test").is_err());
        assert!(validate_gemini_api_key("AIza-test ").is_err());
        assert!(validate_gemini_api_key("AIza test").is_err());
        assert!(validate_gemini_api_key("AIza\r\ntest").is_err());
        assert!(validate_gemini_api_key(&"x".repeat(513)).is_err());
    }
}
