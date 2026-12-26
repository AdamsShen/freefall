use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::w;

const CLIENT: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";

fn read_version(root: HKEY, path: &str) -> Option<String> {
    let path = wide(path);
    let mut bytes = [0u16; 128];
    let mut size = (bytes.len() * std::mem::size_of::<u16>()) as u32;
    let result = unsafe {
        RegGetValueW(
            root,
            windows::core::PCWSTR(path.as_ptr()),
            w!("pv"),
            RRF_RT_REG_SZ,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return None;
    }
    if result.is_err() {
        return None;
    }
    let units = (size as usize / 2).saturating_sub(1);
    let version = String::from_utf16_lossy(&bytes[..units]);
    (!version.is_empty() && version != "0.0.0.0").then_some(version)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

pub fn installed_version() -> Option<String> {
    let machine = format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{CLIENT}");
    let machine_native = format!(r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{CLIENT}");
    let user = format!(r"Software\Microsoft\EdgeUpdate\Clients\{CLIENT}");
    read_version(HKEY_LOCAL_MACHINE, &machine)
        .or_else(|| read_version(HKEY_LOCAL_MACHINE, &machine_native))
        .or_else(|| read_version(HKEY_CURRENT_USER, &user))
}

#[cfg(test)]
mod tests {
    use super::installed_version;

    #[test]
    fn this_machine_has_a_real_webview2_runtime() {
        let version = installed_version().expect("WebView2 runtime is installed");
        assert_ne!(version, "0.0.0.0");
        assert!(version.chars().next().is_some_and(|c| c.is_ascii_digit()));
    }
}
