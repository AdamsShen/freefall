//! Windows native opening for the brain's `open "name"` command.
//!
//! URLs are handed to the registered protocol handler, paths open through
//! Explorer or their registered handler, and plain app names are matched
//! exactly (case-insensitively) against Start menu shortcuts before falling
//! back to ShellExecute's PATH/App Paths lookup.

use std::path::{Path, PathBuf};

use freefall_client_core::protocol::Mode;
use windows::Win32::System::Registry::{HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppAlias {
    Browser,
    WeChat,
}

/// Resolve the names a Live model commonly produces for the same two apps.
fn app_alias(name: &str) -> Option<AppAlias> {
    match normalized(name).as_str() {
        "browser" | "web browser" | "default browser" | "浏览器" | "默认浏览器" => Some(AppAlias::Browser),
        "wechat" | "weixin" | "微信" => Some(AppAlias::WeChat),
        _ => None,
    }
}

fn registry_string(root: HKEY, path: &str, value: &str) -> Option<String> {
    let path = wide(path);
    let value = wide(value);
    let mut size = 0u32;
    // SAFETY: both strings are NUL-terminated; the first call asks for the
    // exact UTF-16 byte count of the key's default value.
    let first = unsafe {
        RegGetValueW(
            root,
            PCWSTR(path.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if first.is_err() || size < 2 {
        return None;
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: the buffer is large enough for the size returned by the first
    // call and remains live for this call.
    let second = unsafe {
        RegGetValueW(
            root,
            PCWSTR(path.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if second.is_err() {
        return None;
    }
    let units = (size as usize / 2).saturating_sub(1);
    let value = String::from_utf16_lossy(&buffer[..units]);
    let value = value.trim().trim_matches('"').trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn executable_from_command(command: &str) -> Option<String> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"')?;
        let executable = &rest[..end];
        return (!executable.is_empty()).then(|| executable.to_string());
    }
    let lower = command.to_ascii_lowercase();
    let end = lower
        .find(".exe")
        .map_or_else(|| command.find(char::is_whitespace).unwrap_or(command.len()), |n| n + 4);
    let executable = command[..end].trim();
    (!executable.is_empty()).then(|| executable.to_string())
}

fn default_browser_executable() -> Option<String> {
    let prog_id = registry_string(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice",
        "ProgId",
    )?;
    let command = registry_string(HKEY_CLASSES_ROOT, &format!(r"{prog_id}\shell\open\command"), "")?;
    let executable = executable_from_command(&command)?;
    Path::new(&executable).is_file().then_some(executable)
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
    if let Some(alias) = app_alias(target) {
        match alias {
            AppAlias::Browser => return default_browser_executable().ok_or_else(|| "open_not_found".into()),
            AppAlias::WeChat => {
                let shortcuts = start_menu_shortcuts();
                let candidates = super::appindex::candidates();
                for spelling in ["微信", "Weixin", "WeChat"] {
                    if let Some(path) = unique_shortcut(spelling, shortcuts.iter().cloned()) {
                        return Ok(path.to_string_lossy().into_owned());
                    }
                    if let Some(app) = crate::apnames::choose(spelling, &candidates) {
                        return Ok(app.path.clone());
                    }
                }
                return Err("open_not_found".into());
            }
        }
    }
    if let Some(shortcut) = unique_shortcut(target, start_menu_shortcuts()) {
        return Ok(shortcut.to_string_lossy().into_owned());
    }
    // The name of an app, the way the Mac client reads it: the file name
    // of its shortcut, the name of its executable, the name it published
    // (`ProductName`) or the name the installer published (`DisplayName`).
    // `open "WeChat"` and `open "微信"` both find the same app.
    if let Some(app) = crate::apnames::choose(target, &super::appindex::candidates()) {
        return Ok(app.path.clone());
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

/// What an `open` opened, in the words the brain understands
/// (`docs/PROTOCOL.md`): a URL, a mail draft, an app or a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    App,
    Folder,
    Url,
    Draft,
}

impl OpenKind {
    pub fn as_str(self) -> &'static str {
        match self {
            OpenKind::App => "app",
            OpenKind::Folder => "folder",
            OpenKind::Url => "url",
            OpenKind::Draft => "draft",
        }
    }
}

/// What was opened, and the name of the app that came up (Drive only).
pub struct Opened {
    pub kind: OpenKind,
    pub app_name: Option<String>,
}

/// The kind of target a name resolves to: a link, a known folder, a path
/// that exists on disk, a Start menu shortcut, or a plain app name.
fn kind_of(name: &str) -> OpenKind {
    let target = name.trim().trim_matches('"');
    if is_link(target) {
        return if target.to_ascii_lowercase().starts_with("mailto:") {
            OpenKind::Draft
        } else {
            OpenKind::Url
        };
    }
    if known_folder(target).is_some() {
        return OpenKind::Folder;
    }
    let path = PathBuf::from(target);
    if path.is_dir() {
        return OpenKind::Folder;
    }
    if path.exists() {
        return OpenKind::App;
    }
    if unique_shortcut(target, start_menu_shortcuts()).is_some() {
        return OpenKind::App;
    }
    OpenKind::App
}

/// The display name of the app a shortcut or executable points at, so the
/// brain can name the app that came up (as the Mac client does).
fn app_name_for(file: &str) -> Option<String> {
    let path = PathBuf::from(file);
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
        return path.file_stem().and_then(|s| s.to_str()).map(str::to_string);
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        // The name the user calls the app ("微信", "Google Chrome"). It is
        // the same name `client.state` reports for the app in front, so
        // the brain can tell that the app it opened is the one in front.
        return super::appindex::display_name_for_path(&path.to_string_lossy());
    }
    None
}

pub fn open(name: &str, mode: Mode) -> Result<&'static str, String> {
    open_detailed(name, mode).map(|_| "shell")
}

/// `open`, with what it opened: the kind for the brain and, in Drive, the
/// name of the app that came up.
pub fn open_detailed(name: &str, mode: Mode) -> Result<Opened, String> {
    if mode.posts_nothing() {
        return Err("bad_command: nothing opens in this mode".into());
    }
    let file = resolve(name).map_err(|_| format!("open_not_found: {name}"))?;
    let kind = kind_of(name);
    shell_execute(&file, mode).map_err(|error| {
        if is_link(name) || Path::new(&file).exists() {
            error
        } else {
            format!("open_not_found: {name}")
        }
    })?;
    let app_name = match mode {
        Mode::Drive if kind == OpenKind::App => app_name_for(&file),
        _ => None,
    };
    Ok(Opened { kind, app_name })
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

    #[test]
    fn spoken_app_aliases_are_the_same_target() {
        assert_eq!(app_alias("browser"), Some(AppAlias::Browser));
        assert_eq!(app_alias("BROWSER.EXE"), Some(AppAlias::Browser));
        assert_eq!(app_alias("浏览器"), Some(AppAlias::Browser));
        assert_eq!(app_alias("默认浏览器"), Some(AppAlias::Browser));
        assert_eq!(app_alias("WeChat"), Some(AppAlias::WeChat));
        assert_eq!(app_alias("Weixin.exe"), Some(AppAlias::WeChat));
        assert_eq!(app_alias("微信"), Some(AppAlias::WeChat));
        assert_eq!(app_alias("微信开发者工具"), None);
        assert_eq!(app_alias("explorer"), None);
    }

    #[test]
    fn a_registered_browser_command_yields_its_executable() {
        assert_eq!(
            executable_from_command(
                r#""C:\Program Files\Google\Chrome\Application\chrome.exe" --single-argument %1"#
            ),
            Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe".into())
        );
        assert_eq!(
            executable_from_command(r"C:\Program Files\Mozilla Firefox\firefox.exe %1"),
            Some(r"C:\Program Files\Mozilla Firefox\firefox.exe".into())
        );
    }

    #[test]
    #[ignore = "uses the installed browser and WeChat on this Windows machine"]
    fn this_machine_resolves_the_ambiguous_voice_names_to_real_apps() {
        let browser = resolve("browser").expect("the registered default browser");
        let wechat = resolve("WeChat").expect("the installed WeChat app");
        assert!(Path::new(&browser).is_file(), "{browser}");
        assert!(Path::new(&wechat).is_file(), "{wechat}");
    }

    #[test]
    fn the_kind_of_a_name_is_what_the_brain_expects() {
        // The brain reads `observed.open` to know whether it opened an app, a
        // folder, a link or a mail draft (docs/PROTOCOL.md).
        assert_eq!(kind_of("https://example.com"), OpenKind::Url);
        assert_eq!(kind_of("mailto:user@example.com"), OpenKind::Draft);
        assert_eq!(kind_of("\"https://example.com\""), OpenKind::Url);
        // A plain app name, a path and a Start menu shortcut are all apps.
        assert_eq!(kind_of("WeChat"), OpenKind::App);
        assert_eq!(kind_of("C:\\Windows\\System32\\notepad.exe"), OpenKind::App);
        // A directory on disk is a folder.
        assert_eq!(kind_of("C:\\Windows"), OpenKind::Folder);
        assert_eq!(OpenKind::App.as_str(), "app");
        assert_eq!(OpenKind::Folder.as_str(), "folder");
        assert_eq!(OpenKind::Url.as_str(), "url");
        assert_eq!(OpenKind::Draft.as_str(), "draft");
    }
}

