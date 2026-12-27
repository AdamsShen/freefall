use serde::Serialize;
use std::path::{Path, PathBuf};

pub const STARTUP_ARGUMENT: &str = "--startup";
pub const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const VALUE_NAME: &str = "Freefall";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupRegistration {
    pub enabled: bool,
    pub registered: bool,
    pub needs_repair: bool,
}

trait RegistrationBackend {
    fn read(&self) -> Result<Option<String>, String>;
    fn write(&self, value: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

pub fn status() -> Result<StartupRegistration, String> {
    let executable = current_executable()?;
    status_with(&platform_backend(), &executable)
}

pub fn set_enabled(enabled: bool) -> Result<StartupRegistration, String> {
    let executable = current_executable()?;
    set_enabled_with(&platform_backend(), &executable, enabled)
}

pub fn command_line_for(executable: &Path) -> Result<String, String> {
    validate_executable(executable)?;
    let path = executable
        .to_str()
        .ok_or_else(|| "Freefall executable path is not valid Unicode".to_string())?;
    let command_line = format!("\"{path}\" {STARTUP_ARGUMENT}");
    if command_line.encode_utf16().count() >= 32_768 {
        return Err("Freefall startup command line is too long".into());
    }
    Ok(command_line)
}

fn current_executable() -> Result<PathBuf, String> {
    let executable = std::env::current_exe().map_err(|error| format!("read Freefall executable path: {error}"))?;
    validate_executable(&executable)?;
    Ok(executable)
}

fn validate_executable(executable: &Path) -> Result<(), String> {
    if !executable.is_absolute() {
        return Err("Freefall executable path must be absolute".into());
    }
    if executable
        .extension()
        .and_then(|extension| extension.to_str())
        .is_none_or(|extension| !extension.eq_ignore_ascii_case("exe"))
    {
        return Err("Freefall startup registration requires an .exe executable".into());
    }
    let Some(path) = executable.to_str() else {
        return Err("Freefall executable path is not valid Unicode".into());
    };
    if path.is_empty() || path.chars().count() > 16_383 {
        return Err("Freefall executable path has an unsupported length".into());
    }
    if path.chars().any(|character| character == '"' || character.is_control()) {
        return Err("Freefall executable path contains unsupported characters".into());
    }
    let metadata = std::fs::metadata(executable)
        .map_err(|_| "Freefall executable does not exist or cannot be read".to_string())?;
    if !metadata.is_file() {
        return Err("Freefall executable path is not a file".into());
    }
    Ok(())
}

fn status_with(backend: &dyn RegistrationBackend, executable: &Path) -> Result<StartupRegistration, String> {
    validate_executable(executable)?;
    let value = backend.read()?;
    let registered = value.as_deref().is_some_and(|value| !value.trim().is_empty());
    let enabled = value
        .as_deref()
        .and_then(registered_executable)
        .is_some_and(|registered| same_executable(&registered, executable));
    Ok(StartupRegistration {
        enabled,
        registered,
        needs_repair: registered && !enabled,
    })
}

fn set_enabled_with(
    backend: &dyn RegistrationBackend,
    executable: &Path,
    enabled: bool,
) -> Result<StartupRegistration, String> {
    validate_executable(executable)?;
    if enabled {
        let command_line = command_line_for(executable)?;
        backend.write(&command_line)?;
        let current = status_with(backend, executable)?;
        if !current.enabled {
            return Err("Windows did not retain the Freefall startup registration".into());
        }
        Ok(current)
    } else {
        backend.delete()?;
        let current = status_with(backend, executable)?;
        if current.registered {
            return Err("Windows did not remove the Freefall startup registration".into());
        }
        Ok(current)
    }
}

fn registered_executable(value: &str) -> Option<PathBuf> {
    let rest = value.trim().strip_prefix('"')?;
    let end = rest.find('"')?;
    let path = &rest[..end];
    let arguments = rest[end + 1..].trim();
    (arguments == STARTUP_ARGUMENT && !path.is_empty()).then(|| PathBuf::from(path))
}

fn same_executable(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .replace('/', "\\")
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

#[cfg(windows)]
fn platform_backend() -> WindowsRunRegistry {
    WindowsRunRegistry::new(RUN_SUBKEY, VALUE_NAME)
}

#[cfg(not(windows))]
fn platform_backend() -> UnsupportedRegistry {
    UnsupportedRegistry
}

#[cfg(not(windows))]
struct UnsupportedRegistry;

#[cfg(not(windows))]
impl RegistrationBackend for UnsupportedRegistry {
    fn read(&self) -> Result<Option<String>, String> {
        Err("Windows startup registration is only available on Windows".into())
    }

    fn write(&self, _value: &str) -> Result<(), String> {
        Err("Windows startup registration is only available on Windows".into())
    }

    fn delete(&self) -> Result<(), String> {
        Err("Windows startup registration is only available on Windows".into())
    }
}

#[cfg(windows)]
struct WindowsRunRegistry {
    subkey: String,
    value_name: String,
}

#[cfg(windows)]
impl WindowsRunRegistry {
    fn new(subkey: &str, value_name: &str) -> Self {
        Self {
            subkey: subkey.into(),
            value_name: value_name.into(),
        }
    }
}

#[cfg(windows)]
impl RegistrationBackend for WindowsRunRegistry {
    fn read(&self) -> Result<Option<String>, String> {
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
        use windows::core::PCWSTR;

        let subkey = wide(&self.subkey);
        let name = wide(&self.value_name);
        let mut buffer = vec![0u16; 32_768];
        let mut size =
            u32::try_from(buffer.len() * std::mem::size_of::<u16>()).expect("fixed registry buffer size fits u32");
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if result == ERROR_FILE_NOT_FOUND || result == ERROR_PATH_NOT_FOUND {
            return Ok(None);
        }
        if result != ERROR_SUCCESS {
            return Err(format!(
                "read Freefall startup registration failed (Windows error {})",
                result.0
            ));
        }
        let units = usize::try_from(size)
            .unwrap_or(buffer.len() * 2)
            .div_ceil(2)
            .min(buffer.len());
        let end = buffer[..units]
            .iter()
            .rposition(|unit| *unit != 0)
            .map_or(0, |index| index + 1);
        Ok(Some(String::from_utf16_lossy(&buffer[..end])))
    }

    fn write(&self, value: &str) -> Result<(), String> {
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
        use windows::core::PCWSTR;

        let subkey = wide(&self.subkey);
        let name = wide(&self.value_name);
        let data = wide(value);
        let bytes = u32::try_from(data.len() * std::mem::size_of::<u16>())
            .map_err(|_| "Freefall startup command line is too long".to_string())?;
        let result = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(name.as_ptr()),
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                bytes,
            )
        };
        if result == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!(
                "write Freefall startup registration failed (Windows error {})",
                result.0
            ))
        }
    }

    fn delete(&self) -> Result<(), String> {
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyValueW};
        use windows::core::PCWSTR;

        let subkey = wide(&self.subkey);
        let name = wide(&self.value_name);
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), PCWSTR(name.as_ptr())) };
        if result == ERROR_SUCCESS || result == ERROR_FILE_NOT_FOUND || result == ERROR_PATH_NOT_FOUND {
            Ok(())
        } else {
            Err(format!(
                "remove Freefall startup registration failed (Windows error {})",
                result.0
            ))
        }
    }
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    struct FakeRegistry {
        value: RefCell<Option<String>>,
        fail_write: bool,
        fail_delete: bool,
    }

    impl FakeRegistry {
        fn empty() -> Self {
            Self {
                value: RefCell::new(None),
                fail_write: false,
                fail_delete: false,
            }
        }

        fn with_value(value: &str) -> Self {
            Self {
                value: RefCell::new(Some(value.into())),
                fail_write: false,
                fail_delete: false,
            }
        }
    }

    impl RegistrationBackend for FakeRegistry {
        fn read(&self) -> Result<Option<String>, String> {
            Ok(self.value.borrow().clone())
        }

        fn write(&self, value: &str) -> Result<(), String> {
            if self.fail_write {
                return Err("write denied".into());
            }
            *self.value.borrow_mut() = Some(value.into());
            Ok(())
        }

        fn delete(&self) -> Result<(), String> {
            if self.fail_delete {
                return Err("delete denied".into());
            }
            *self.value.borrow_mut() = None;
            Ok(())
        }
    }

    fn executable() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "freefall-startup-test-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let executable = root.join("Freefall App.exe");
        std::fs::write(&executable, b"test").unwrap();
        executable
    }

    #[test]
    fn command_line_quotes_spaces_and_accepts_only_owned_hidden_launch() {
        let executable = executable();
        let command_line = command_line_for(&executable).unwrap();
        assert!(command_line.starts_with('"'));
        assert!(command_line.ends_with("\" --startup"));
        assert_eq!(
            registered_executable(&command_line).as_deref(),
            Some(executable.as_path())
        );
    }

    #[test]
    fn unsafe_or_missing_executable_paths_are_rejected() {
        let relative = Path::new(r"target\freefall-windows-app.exe");
        assert!(command_line_for(relative).is_err());

        let invalid_quote = std::env::temp_dir().join("freefall\"quoted.exe");
        assert!(command_line_for(&invalid_quote).is_err());

        let wrong_extension = std::env::temp_dir().join("freefall-windows-app.txt");
        assert!(command_line_for(&wrong_extension).is_err());

        let missing = std::env::temp_dir().join("freefall-does-not-exist.exe");
        assert!(command_line_for(&missing).is_err());
    }

    #[test]
    fn enable_and_disable_are_idempotent_and_registry_value_is_exact() {
        let executable = executable();
        let backend = FakeRegistry::empty();
        let enabled = set_enabled_with(&backend, &executable, true).unwrap();
        assert!(enabled.enabled && enabled.registered && !enabled.needs_repair);
        let first = backend.value.borrow().clone();
        assert_eq!(first.as_deref(), Some(command_line_for(&executable).unwrap().as_str()));

        let enabled_again = set_enabled_with(&backend, &executable, true).unwrap();
        assert_eq!(enabled_again, enabled);
        assert_eq!(backend.value.borrow().as_deref(), first.as_deref());

        let disabled = set_enabled_with(&backend, &executable, false).unwrap();
        assert!(!disabled.enabled && !disabled.registered && !disabled.needs_repair);
        assert!(backend.value.borrow().is_none());
        let disabled_again = set_enabled_with(&backend, &executable, false).unwrap();
        assert_eq!(disabled_again, disabled);
    }

    #[test]
    fn failed_writes_and_deletes_preserve_the_existing_registration() {
        let executable = executable();
        let backend = FakeRegistry::with_value("previous value");
        let backend = FakeRegistry {
            value: RefCell::new(backend.value.into_inner()),
            fail_write: true,
            fail_delete: true,
        };
        assert!(set_enabled_with(&backend, &executable, true).is_err());
        assert_eq!(backend.value.borrow().as_deref(), Some("previous value"));
        assert!(set_enabled_with(&backend, &executable, false).is_err());
        assert_eq!(backend.value.borrow().as_deref(), Some("previous value"));
    }

    #[test]
    fn stale_or_different_launch_entries_are_reported_for_repair() {
        let executable = executable();
        let stale = FakeRegistry::with_value(r#""C:\Old Install\Freefall.exe" --startup"#);
        let status = status_with(&stale, &executable).unwrap();
        assert!(!status.enabled);
        assert!(status.registered);
        assert!(status.needs_repair);

        let other_flags = FakeRegistry::with_value(&format!("\"{}\" --show", executable.to_string_lossy()));
        let status = status_with(&other_flags, &executable).unwrap();
        assert!(!status.enabled);
        assert!(status.registered);
        assert!(status.needs_repair);
    }

    #[cfg(windows)]
    struct RegistryKeyCleanup(String);

    #[cfg(windows)]
    impl Drop for RegistryKeyCleanup {
        fn drop(&mut self) {
            use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyW};
            use windows::core::PCWSTR;

            let subkey = wide(&self.0);
            let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr())) };
        }
    }

    #[cfg(windows)]
    #[test]
    fn real_current_user_registry_boundary_round_trips_and_cleans_up() {
        let subkey = format!(
            r"Software\FreefallStartupRegistrationTest-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        );
        let _cleanup = RegistryKeyCleanup(subkey.clone());
        let backend = WindowsRunRegistry::new(&subkey, "FreefallTest");

        assert_eq!(backend.read().unwrap(), None);
        backend
            .write(r#""C:\Program Files\Freefall\Freefall.exe" --startup"#)
            .unwrap();
        assert_eq!(
            backend.read().unwrap().as_deref(),
            Some(r#""C:\Program Files\Freefall\Freefall.exe" --startup"#)
        );
        backend.delete().unwrap();
        assert_eq!(backend.read().unwrap(), None);
        backend.delete().unwrap();
    }
}
