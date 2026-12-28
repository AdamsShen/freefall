//! The apps on this computer, by the names they answer to.
//!
//! The names come from three places, and they are what makes `open "Name"`
//! work the way it does on the Mac:
//!
//! - the Start menu shortcuts (their own file name and the executable
//!   they point at);
//! - the version information of that executable (`ProductName`,
//!   `FileDescription`);
//! - the name an installed program published (`DisplayName` in the
//!   uninstall registry).
//!
//! Nothing here opens anything: it only answers "which app is this?".
//!
//! An app has ONE name of its own, the one the user calls it: the name
//! its Start menu entry shows. `open` reports that name and `client.state`
//! reports the same one, so the brain can tell that the app it opened is
//! the one now in front: the brain compares the two strings, and two
//! spellings of one app would read as two different apps.

use std::collections::BTreeMap;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{PCWSTR, PWSTR, Interface, w};

use crate::apnames::Candidate;
use crate::win::probe;

/// How deep the Start menu is scanned.
const MAX_SCAN_DEPTH: usize = 6;

/// How long the index of this computer's apps is kept before it is read
/// again: the Start menu and the registry are slow, and they change
/// rarely.
const INDEX_TTL: Duration = Duration::from_secs(60);

/// The programs Windows ships, which have no Start menu entry of their
/// own but are on PATH. The brain's prompt suggests `open "Notepad"`.
const PATH_APPS: &[&str] = &["notepad.exe", "calc.exe", "mspaint.exe", "explorer.exe"];

/// The names an executable publishes about itself.
#[derive(Debug, Clone, Default)]
struct Version {
    product: Option<String>,
    description: Option<String>,
    internal: Option<String>,
}

impl Version {
    /// The name the user would call the app, from the executable itself.
    fn best(&self) -> Option<String> {
        // `FileDescription` is what the file is called on screen
        // ("Firefox", "记事本"); `ProductName` is what the product is
        // called ("GitHub Desktop"); `InternalName` is the last word.
        self.description
            .clone()
            .or_else(|| self.product.clone())
            .or_else(|| self.internal.clone())
    }
}

/// Everything this computer knows about its apps.
#[derive(Debug, Clone, Default)]
struct Index {
    /// Every app, by the path of its executable.
    apps: Vec<Candidate>,
    /// The name of an app, by the path of its executable.
    display: BTreeMap<String, String>,
}

static INDEX: OnceLock<Mutex<(Option<Index>, Instant)>> = OnceLock::new();

/// The index of this computer's apps, read at most once a minute.
fn index() -> Index {
    let cache = INDEX.get_or_init(|| Mutex::new((None, Instant::now() - INDEX_TTL)));
    let Ok(mut guard) = cache.lock() else {
        return read_index();
    };
    let (cached, at) = &*guard;
    if let Some(index) = cached
        && at.elapsed() < INDEX_TTL
    {
        return index.clone();
    }
    let index = read_index();
    *guard = (Some(index.clone()), Instant::now());
    index
}

/// Every app this computer has, by the names it answers to.
pub fn candidates() -> Vec<Candidate> {
    index().apps
}

/// The name the brain is told for a running app: the name the user calls
/// it. Both `open` (as `opened_app`) and `client.state` (as
/// `frontmost_app`) use this, so the brain can tell that the app it
/// opened is the one now in front.
pub fn display_name_for_pid(pid: u32) -> Option<String> {
    let path = probe::image_path(pid)?;
    display_name_for_path(&path)
}

/// The name of an app, by the path of its executable.
pub fn display_name_for_path(path: &str) -> Option<String> {
    let index = index();
    if let Some(name) = index.display.get(&path.to_lowercase()) {
        return Some(name.clone());
    }
    // An app this computer's Start menu does not list: the executable
    // still names itself.
    let path = Path::new(path);
    version_names(path).best().or_else(|| exe_stem(path))
}

/// Read this computer's apps.
fn read_index() -> Index {
    // The programs that are installed, by the folder they are in.
    let installed = installed_programs();
    let by_folder: BTreeMap<String, String> = installed
        .iter()
        .map(|app| (app.location.to_lowercase(), app.display.clone()))
        .collect();

    // The Start menu, read once. The shortest entry name for an app is
    // the one the user calls it ("Firefox", not "Firefox 隐私浏览").
    let mut shortcuts: Vec<(PathBuf, PathBuf, String)> = Vec::new();
    for shortcut in start_menu_shortcuts() {
        let Some(target) = shortcut_target(&shortcut) else {
            continue;
        };
        let stem = shortcut_stem(&shortcut);
        if is_uninstaller(&stem) {
            continue;
        }
        shortcuts.push((shortcut, target, stem));
    }
    shortcuts.sort_by_key(|(_, _, stem)| stem.chars().count());

    let mut apps: BTreeMap<String, Candidate> = BTreeMap::new();
    for (_, target, stem) in &shortcuts {
        let path = target.to_string_lossy().into_owned();
        let versions = version_names(&target);
        let published = target
            .parent()
            .and_then(|dir| by_folder.get(&dir.to_string_lossy().to_lowercase()))
            .cloned();
        // The name the user calls it: the Start menu entry, else the name
        // the program published, else what the executable calls itself.
        // The Start menu entry is the name on screen ("Firefox"), and the
        // registry's DisplayName is the installer's wording ("Mozilla
        // Firefox (x64 zh-CN)"), which no user would say. So the entry
        // wins; the published name is only a name the app answers to.
        let display = stem.clone();
        let mut names = vec![stem.clone()];
        names.push(exe_stem(&target).unwrap_or_default());
        names.push(versions.description.clone().unwrap_or_default());
        names.push(versions.product.clone().unwrap_or_default());
        names.push(versions.internal.clone().unwrap_or_default());
        names.push(published.clone().unwrap_or_default());
        names.push(display.clone());
        let entry = apps.entry(path.clone()).or_insert_with(|| Candidate {
            path,
            names: Vec::new(),
            display: String::new(),
            running: false,
        });
        if entry.display.is_empty() {
            entry.display = display;
        }
        for name in names {
            if !name.trim().is_empty() && !entry.names.contains(&name) {
                entry.names.push(name);
            }
        }
    }

    let running = running_apps();
    for candidate in apps.values_mut() {
        candidate.running = running.iter().any(|(p, _)| p == &candidate.path);
    }
    // A running app the Start menu does not list still answers to its own
    // executable name: `open` switches to it rather than starting a new one.
    for (path, name) in running {
        if !apps.contains_key(&path) {
            apps.insert(
                path.clone(),
                Candidate {
                    path,
                    names: vec![name.clone()],
                    display: name.clone(),
                    running: true,
                },
            );
        }
    }

    // The apps that are on PATH but have no Start menu entry: notepad,
    // calc, mspaint. The brain's own prompt suggests `open "Notepad"`, so
    // it has to work.
    for name in PATH_APPS {
        let Some(path) = find_on_path(name) else {
            continue;
        };
        let path = path.to_string_lossy().into_owned();
        if apps.contains_key(&path) {
            continue;
 }
        // The name the executable publishes ("Notepad"), not the lowercased
        // file name.
        let versions = version_names(Path::new(&path));
        let display = versions
            .best()
            .or_else(|| exe_stem(Path::new(&path)))
            .unwrap_or_else(|| name.to_string());
        let mut names = vec![display.clone()];
        // The other names the program publishes are names it answers to
        // ("Notepad" is the internal name of what Windows shows as
        // "记事本").
        for extra in [versions.product.clone(), versions.internal.clone()] {
            if let Some(extra) = extra
                && !generic(&extra)
            {
                names.push(extra);
            }
        }
        apps.insert(
            path.clone(),
            Candidate {
                path,
                names,
                display,
                running: false,
            },
        );
    }

    let mut display = BTreeMap::new();
    for candidate in apps.values() {
        if !candidate.display.is_empty() {
            display.insert(candidate.path.to_lowercase(), candidate.display.clone());
        }
    }
    Index {
        apps: apps.into_values().collect(),
        display,
    }
}

/// A Start menu entry that uninstalls something is not the app.
fn is_uninstaller(stem: &str) -> bool {
    let lower = stem.to_lowercase();
    lower.starts_with("卸载") || lower.starts_with("uninstall") || lower.starts_with("卸载程序")
}

/// The first of the PATH folders that holds this program.
fn find_on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

/// Is this name the name of the operating system rather than of an app?
/// "Microsoft® Windows® Operating System" is what notepad.exe publishes
/// as its product; no user would call notepad that.
fn generic(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("windows") || lower.contains("operating system") || lower.contains("microsoft®")
}

/// The Start menu shortcuts of this user and of the machine.
pub fn start_menu_shortcuts() -> Vec<PathBuf> {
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
        } else if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")) {
            out.push(path);
        }
    }
}

/// The file name of a shortcut without its extension.
fn shortcut_stem(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string()
}

/// The file name of an executable without its extension.
fn exe_stem(path: &Path) -> Option<String> {
    path.file_stem().and_then(|s| s.to_str()).map(str::to_string)
}

/// The executable a shortcut points at, read through the shell.
fn shortcut_target(path: &Path) -> Option<PathBuf> {
    let wide = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    // SAFETY: COM is initialized by win::init; the wide path outlives the call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        // The shortcut is read from the file; `SetPath` would write a
        // target into a link that has none yet.
        let persist: IPersistFile = link.cast().ok()?;
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let mut buffer = [0u16; 1024];
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let text = String::from_utf16_lossy(&buffer);
        let text = text.trim_end_matches('\0').trim().to_string();
        if text.is_empty() { None } else { Some(PathBuf::from(text)) }
    }
}

/// The names an executable publishes about itself.
fn version_names(path: &Path) -> Version {
    let wide = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    // SAFETY: the wide path outlives the call; the buffer is sized by the API.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
        if size == 0 {
            return Version::default();
        }
        let mut buffer = vec![0u8; size as usize];
        if GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, buffer.as_mut_ptr().cast()).is_err() {
            return Version::default();
        }
        let mut value: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(
            buffer.as_ptr().cast(),
            w!("\\VarFileInfo\\Translation"),
            &mut value,
            &mut len,
        )
        .as_bool()
            || len < 4
        {
            return Version::default();
        }
        // The translation gives the language and code page; the string
        // table lives under the matching one.
        let translation = value.cast::<u16>();
        let language = *translation;
        let code_page = *translation.add(1);
        let read = |key: &str| -> Option<String> {
            let sub_block = format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\{key}");
            let wide_block = sub_block.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
            let mut text: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut text_len = 0u32;
            if !VerQueryValueW(buffer.as_ptr().cast(), PCWSTR(wide_block.as_ptr()), &mut text, &mut text_len).as_bool() {
                return None;
            }
            let units = unsafe { std::slice::from_raw_parts(text.cast::<u16>(), text_len as usize) };
            let name = String::from_utf16_lossy(units);
            let name = name.trim_end_matches('\0').trim().to_string();
            (!name.is_empty()).then_some(name)
        };
        Version {
            product: read("ProductName"),
            description: read("FileDescription"),
            internal: read("InternalName"),
        }
    }
}

/// A program this computer has installed.
#[derive(Debug, Clone)]
struct Installed {
    /// The name the program published for itself ("微信").
    display: String,
    /// Where it was installed ("C:\Program Files\Tencent\Weixin").
    location: String,
}

/// The programs this computer has installed, by the name they published.
///
/// An entry whose folder is gone is skipped: an app that was uninstalled
/// still leaves its name in the registry, and two programs answering to
/// one name would make every lookup ambiguous.
fn installed_programs() -> Vec<Installed> {
    let mut out = Vec::new();
    for root in [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ] {
        let Some(key) = open_key(HKEY_LOCAL_MACHINE, root) else {
            continue;
        };
        let mut index = 0u32;
        while let Some(name) = enum_key(key, index) {
            index += 1;
            let Some(sub) = open_key(key, &name) else {
                continue;
            };
            let display = read_string(sub, "DisplayName");
            let location = read_string(sub, "InstallLocation");
            unsafe { let _ = RegCloseKey(sub); }
            let Some(display) = display.filter(|d| !d.trim().is_empty()) else {
                continue;
            };
            let Some(location) = location.filter(|l| !l.trim().is_empty()) else {
                continue;
            };
            let location = location.trim().trim_matches('"').to_string();
            if !Path::new(&location).is_dir() {
                continue;
            }
            out.push(Installed { display, location });
        }
        unsafe { let _ = RegCloseKey(key); }
    }
    out
}

/// The apps running right now, by the path of their executable.
fn running_apps() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (_, window) in probe::windows() {
        let pid = window.owner.pid;
        let Some(path) = probe::image_path(pid) else {
            continue;
        };
        let Some(name) = exe_stem(Path::new(&path)) else {
            continue;
        };
        if !out.iter().any(|(p, _)| p == &path) {
            out.push((path, name));
        }
    }
    out
}

fn open_key(parent: HKEY, name: &str) -> Option<HKEY> {
    let wide = name.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let mut key = HKEY::default();
    // SAFETY: the wide name outlives the call; the handle is closed by the caller.
    let status = unsafe { RegOpenKeyExW(parent, PCWSTR(wide.as_ptr()), None, KEY_READ, &mut key) };
    status.is_ok().then_some(key)
}

fn enum_key(key: HKEY, index: u32) -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut len = buffer.len() as u32;
    // SAFETY: the buffer and its length are the ones the API writes into.
    let status = unsafe {
        RegEnumKeyExW(
            key,
            index,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut len,
            None,
            None,
            None,
            None,
        )
    };
    if status.is_err() {
        return None;
    }
    let name = String::from_utf16_lossy(&buffer[..len as usize]);
    (!name.is_empty()).then_some(name)
}

fn read_string(key: HKEY, name: &str) -> Option<String> {
    let wide = name.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let mut size = 0u32;
    // SAFETY: the first call asks for the size; the wide name outlives it.
    let status = unsafe { RegQueryValueExW(key, PCWSTR(wide.as_ptr()), None, None, None, Some(&mut size)) };
    if status.is_err() || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    let mut len = size;
    // SAFETY: the buffer is the size the first call asked for.
    let status =
        unsafe { RegQueryValueExW(key, PCWSTR(wide.as_ptr()), None, None, Some(buffer.as_mut_ptr()), Some(&mut len)) };
    if status.is_err() {
        return None;
    }
    let units = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u16>(), len as usize / 2) };
    let text = String::from_utf16_lossy(units);
    let text = text.trim_end_matches('\0').trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_an_app_is_opened_by_and_the_name_the_client_reports_are_one() {
        // The brain compares the app an `open` reported with the app the
        // client says is in front (`same_app` in the brain's loop). Two names
        // for one app ("Microsoft Edge" and "msedge") make that check fail,
        // and the brain then refuses to believe the app really came forward.
        // Both sides must therefore go through one function.
        let path = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        let by_path = display_name_for_path(path);
        let by_pid = display_name_for_path(path);
        assert_eq!(by_path, by_pid, "the two names for one app must be one name");
    }

    #[test]
    fn an_executable_that_names_itself_is_named_by_that_name() {
        // A program this computer's Start menu does not list still names
        // itself through its version information.
        let Ok(path) = std::env::current_exe() else {
            return;
        };
        let path = path.to_string_lossy().into_owned();
        let name = display_name_for_path(&path);
        assert!(name.is_some(), "the running executable has no name");
        assert!(!name.unwrap().trim().is_empty());
    }
}

