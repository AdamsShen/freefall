//! Windows native opening for the brain's `open "name"` command.
//!
//! URLs are handed to the registered protocol handler, paths open through
//! Explorer or their registered handler, and plain app names are matched
//! exactly (case-insensitively) against Start menu shortcuts before falling
//! back to ShellExecute's PATH/App Paths lookup.

use std::path::{Path, PathBuf};

use freefall_client_core::protocol::Mode;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWMINNOACTIVE, SW_SHOWNORMAL};
use windows::core::{PCWSTR, w};

const MAX_SCAN_DEPTH: usize = 6;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_link(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

fn normalized(name: &str) -> String {
    let trimmed = name.trim().trim_matches('"');
    let lower = trimmed.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).trim().to_string()
}

fn shortcut_matches(query: &str, path: &Path) -> bool {
    if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")) {
        return false;
    }
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| normalized(stem) == query)
}

fn unique_shortcut(query: &str, candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let query = normalized(query);
    if query.is_empty() {
        return None;
    }
    let hits: Vec<PathBuf> = candidates
        .into_iter()
        .filter(|path| shortcut_matches(&query, path))
        .collect();
    (hits.len() == 1).then(|| hits[0].clone())
}

fn collect_shortcuts(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_shortcuts(&path, depth + 1, out);
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

fn start_menu_shortcuts() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(program_data) = std::env::var_os("ProgramData") {
        roots.push(PathBuf::from(program_data).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    let mut out = Vec::new();
    for root in roots {
        collect_shortcuts(&root, 0, &mut out);
    }
    out
}

fn known_folder(name: &str) -> Option<PathBuf> {
    let key = name.trim().to_lowercase();
    let profile = PathBuf::from(std::env::var_os("USERPROFILE")?);
    let leaf = match key.as_str() {
        "downloads" | "下载" => "Downloads",
        "documents" | "文档" => "Documents",
        "desktop" | "桌面" => "Desktop",
        "pictures" | "图片" => "Pictures",
        "music" | "音乐" => "Music",
        "videos" | "视频" => "Videos",
        "home" | "用户" | "主目录" => return Some(profile),
        _ => return None,
    };
    let path = profile.join(leaf);
    path.is_dir().then_some(path)
}

fn resolve(name: &str) -> Result<String, String> {
    let target = name.trim().trim_matches('"');
    if target.is_empty() || target.chars().any(char::is_control) {
        return Err("open_not_found".into());
    }
    if is_link(target) {
        return Ok(target.to_string());
    }
    if let Some(path) = known_folder(target) {
        return Ok(path.to_string_lossy().into_owned());
    }
    let direct = PathBuf::from(target);
    if direct.exists() {
        return Ok(direct.to_string_lossy().into_owned());
    }
    if let Some(shortcut) = unique_shortcut(target, start_menu_shortcuts()) {
        return Ok(shortcut.to_string_lossy().into_owned());
    }
    Ok(target.to_string())
}

fn shell_execute(file: &str, mode: Mode) -> Result<(), String> {
    let file = wide(file);
    let show = if mode == Mode::Background {
        SW_SHOWMINNOACTIVE
    } else {
        SW_SHOWNORMAL
    };
    // SAFETY: every pointer is a live, NUL-terminated UTF-16 string for the
    // duration of the call. No parameters or working directory are supplied.
    let result = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(file.as_ptr()), PCWSTR::null(), PCWSTR::null(), show) };
    let code = result.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!("open_failed: Windows ShellExecute returned {code}"))
    }
}

pub fn open(name: &str, mode: Mode) -> Result<&'static str, String> {
    if mode.posts_nothing() {
        return Err("bad_command: nothing opens in this mode".into());
    }
    let file = resolve(name).map_err(|_| format!("open_not_found: {name}"))?;
    shell_execute(&file, mode).map_err(|error| {
        if is_link(name) || Path::new(&file).exists() {
            error
        } else {
            format!("open_not_found: {name}")
        }
    })?;
    Ok("shell")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_passed_to_the_registered_protocol_handler() {
        assert!(is_link("https://example.com/path"));
        assert!(is_link("mailto:user@example.com"));
        assert!(!is_link("WeChat"));
    }

    #[test]
    fn app_names_match_one_exact_shortcut_case_insensitively() {
        let paths = vec![
            PathBuf::from(r"C:\Start\微信.lnk"),
            PathBuf::from(r"C:\Start\WeChat.lnk"),
            PathBuf::from(r"C:\Start\Notepad.lnk"),
        ];
        assert_eq!(unique_shortcut("wechat", paths.clone()), Some(PathBuf::from(r"C:\Start\WeChat.lnk")));
        assert_eq!(unique_shortcut("Notepad.exe", paths.clone()), Some(PathBuf::from(r"C:\Start\Notepad.lnk")));
    }

    #[test]
    fn ambiguous_or_missing_shortcuts_are_not_guessed() {
        let paths = vec![
            PathBuf::from(r"C:\A\Chat.lnk"),
            PathBuf::from(r"C:\B\Chat.lnk"),
            PathBuf::from(r"C:\A\Chatter.lnk"),
        ];
        assert_eq!(unique_shortcut("Chat", paths.clone()), None);
        assert_eq!(unique_shortcut("WeChat", paths), None);
    }
}
