//! Process identity (OpenProcess plus GetProcessTimes) and the top-level
//! window list (EnumWindows, visible, not cloaked). The decisions are in
//! [`crate::winlist`]; this only reads the raw values.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use freefall_client_core::privacy::{ProcessProbe, WindowInfo};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, RECT, WAIT_TIMEOUT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindowDisplayAffinity, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, PWSTR};

use crate::winlist::{self, RawWindow};

struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open(pid: u32) -> Option<Process> {
    if pid == 0 {
        return None;
    }
    // SAFETY: query access plus SYNCHRONIZE (to tell a live process from an
    // exited one); the handle is owned by Process.
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }
        .ok()
        .map(Process)
}

/// The creation time of a running process (FILETIME ticks), None when the
/// pid is gone, has exited, or cannot be opened.
pub fn start_time(pid: u32) -> Option<u64> {
    let p = open(pid)?;
    // A process object outlives its process while anyone holds a handle.
    // Signalled means exited. (GetProcessTimes' exit time is undefined while
    // the process runs, so it cannot answer this.)
    // SAFETY: a zero timeout wait on a handle we own.
    if unsafe { WaitForSingleObject(p.0, 0) } != WAIT_TIMEOUT {
        return None;
    }
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: four valid out pointers for the duration of the call.
    unsafe { GetProcessTimes(p.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    let t = winlist::filetime(created.dwLowDateTime, created.dwHighDateTime);
    (t != 0).then_some(t)
}

/// [`start_time`] remembered per pid for one read (a tree has thousands of
/// nodes from a handful of processes).
pub fn memo_start_time() -> impl Fn(u32) -> Option<u64> {
    let seen = std::cell::RefCell::new(std::collections::HashMap::new());
    move |pid| *seen.borrow_mut().entry(pid).or_insert_with(|| start_time(pid))
}

/// Full image path of a process (for `--private NAME`).
pub fn image_path(pid: u32) -> Option<String> {
    let p = open(pid)?;
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: buf holds len u16s; len is updated to the written length.
    unsafe { QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

pub fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

pub fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: valid out pointer; an invalid hwnd yields pid 0.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

unsafe extern "system" fn collect(h: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec<HWND> passed to EnumWindows or
    // EnumChildWindows below, alive for the call.
    let out = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    out.push(h);
    BOOL(1)
}

/// Every top-level window, topmost first.
pub fn raw_windows() -> Vec<RawWindow> {
    let mut hwnds: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into `hwnds`, which outlives the call.
    if unsafe { EnumWindows(Some(collect), LPARAM(&mut hwnds as *mut Vec<HWND> as isize)) }.is_err() {
        return Vec::new();
    }
    hwnds.into_iter().map(raw_window).collect()
}

pub fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buf is a valid out buffer; a stale handle yields 0 characters.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The text control inside `top` that can take posted characters.
/// Windows 11 Notepad ignores `WM_CHAR` on the frame, and reports no focus
/// window while it is in the background, so keys have to go to this child.
/// A password edit is left out.
pub fn text_child(top: HWND) -> Option<HWND> {
    let mut children: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into `children`, which outlives the call.
    let _ = unsafe {
        EnumChildWindows(
            Some(top),
            Some(collect),
            LPARAM(&mut children as *mut Vec<HWND> as isize),
        )
    };
    children.into_iter().find(|child| {
        let class = class_name(*child);
        let text = class == "Edit" || class.starts_with("RichEdit");
        // SAFETY: a stale child reads as style 0 and is skipped by the class check.
        let style = unsafe { GetWindowLongPtrW(*child, GWL_STYLE) } as u32;
        let visible = unsafe { IsWindowVisible(*child) }.as_bool();
        text && visible && style & 0x0020 == 0
    })
}

/// A window's title (only read to list the windows `--private NAME`
/// considered when none matched).
pub fn title(raw: isize) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buf is a valid out buffer; a stale handle yields 0 characters.
    let n = unsafe { GetWindowTextW(hwnd(raw), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// A Store app frame's child windows as (class, pid, hwnd); empty for any
/// other window (only the frame is ever re-attributed, see winlist::owner).
fn hosted(h: HWND, class: &str) -> Vec<(String, u32, isize)> {
    if class != winlist::FRAME_HOST_CLASS {
        return Vec::new();
    }
    let mut children: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into `children`, which outlives the call.
    let _ = unsafe { EnumChildWindows(Some(h), Some(collect), LPARAM(&mut children as *mut Vec<HWND> as isize)) };
    children
        .into_iter()
        .map(|c| (class_name(c), pid_of(c), c.0 as isize))
        .collect()
}

/// The app process a top-level window belongs to, and the window UI
/// Automation starts from (a Store app's CoreWindow, else the window).
pub fn owner_of(h: HWND) -> (u32, isize) {
    let class = class_name(h);
    let pid = pid_of(h);
    let raw = RawWindow {
        hwnd: h.0 as isize,
        pid,
        hosted: hosted(h, &class),
        frame_host: frame_host(pid, &class),
        class,
        ..Default::default()
    };
    winlist::owner(&raw)
}

/// The window's process is ApplicationFrameHost.exe; only asked for windows
/// of the Store frame class (an image path read per frame, not per window).
fn frame_host(pid: u32, class: &str) -> bool {
    class == winlist::FRAME_HOST_CLASS && image_path(pid).is_some_and(|p| winlist::is_frame_host_image(&p))
}

fn raw_window(h: HWND) -> RawWindow {
    // SAFETY: read-only queries on a window handle; a stale handle fails harmlessly.
    unsafe {
        let mut cloaked = 0u32;
        let cloaked =
            DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4).is_ok() && cloaked != 0;
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            let _ = GetWindowRect(h, &mut r);
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let class = class_name(h);
        let pid = pid_of(h);
        RawWindow {
            hwnd: h.0 as isize,
            pid,
            hosted: hosted(h, &class),
            frame_host: frame_host(pid, &class),
            class,
            visible: IsWindowVisible(h).as_bool(),
            cloaked,
            iconic: IsIconic(h).as_bool(),
            tool: ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0,
            bounds: [r.left, r.top, r.right, r.bottom],
            see_through: ex & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) != 0,
            excluded_from_capture: {
                let mut affinity = 0u32;
                // An unreadable affinity counts as excluded: it never covers a vault.
                GetWindowDisplayAffinity(h, &mut affinity).is_err() || affinity != 0
            },
        }
    }
}

/// Visible top-level windows with their app instance, topmost first.
pub fn windows() -> Vec<(isize, WindowInfo)> {
    winlist::window_infos(&raw_windows(), &start_time)
}

/// On-screen password manager windows, `[x, y, w, h]` (winlist::password_manager_rects).
pub fn password_manager_windows() -> Vec<[f64; 4]> {
    let seen = std::cell::RefCell::new(std::collections::HashMap::new());
    let exe = |pid: u32| seen.borrow_mut().entry(pid).or_insert_with(|| image_path(pid)).clone();
    winlist::password_manager_rects(&raw_windows(), &exe, &title)
}

/// On-screen password fields, `[x, y, w, h]` in physical pixels.
/// A failed UI Automation read is an error: the caller must not send the frame.
pub fn password_field_rects() -> Result<Vec<[f64; 4]>, String> {
    use std::mem::ManuallyDrop;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation8, IUIAutomation, IUIAutomation2, TreeScope_Descendants, UIA_IsPasswordPropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::Interface;

    // SAFETY: COM is initialized on this thread by win::init. The reads do not keep the elements.
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("password fields: {e}"))?;
        let bounded: IUIAutomation2 = uia
            .cast()
            .map_err(|e| format!("password fields: bounded automation unavailable: {e}"))?;
        bounded
            .SetConnectionTimeout(1_000)
            .map_err(|e| format!("password fields: connection timeout: {e}"))?;
        bounded
            .SetTransactionTimeout(2_000)
            .map_err(|e| format!("password fields: transaction timeout: {e}"))?;
        let deadline = Instant::now() + Duration::from_secs(3);
        let value = VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_BOOL,
                    Anonymous: VARIANT_0_0_0 { boolVal: true.into() },
                    ..Default::default()
                }),
            },
        };
        let condition = uia
            .CreatePropertyCondition(UIA_IsPasswordPropertyId, &value)
            .map_err(|e| format!("password fields: {e}"))?;
        let roots: Vec<_> = raw_windows()
            .into_iter()
            .filter(|window| window.visible && !window.cloaked && !window.iconic)
            .map(|window| hwnd(window.hwnd))
            .collect();
        if roots.is_empty() {
            let foreground = GetForegroundWindow();
            if foreground.0.is_null() {
                return Err("password fields: no window to check".into());
            }
        }
        let mut rects = Vec::new();
        for hwnd in roots {
            if Instant::now() >= deadline {
                return Err("password fields: automation time budget exceeded".into());
            }
            let Ok(root) = uia.ElementFromHandle(hwnd) else {
                continue;
            };
            if Instant::now() >= deadline {
                return Err("password fields: automation time budget exceeded".into());
            }
            let Ok(found) = root.FindAll(TreeScope_Descendants, &condition) else {
                return Err("password fields: a window could not be checked".into());
            };
            if Instant::now() >= deadline {
                return Err("password fields: automation time budget exceeded".into());
            }
            let count = found.Length().map_err(|e| format!("password fields: {e}"))?;
            for index in 0..count {
                let element = found.GetElement(index).map_err(|e| format!("password fields: {e}"))?;
                if element.CurrentIsOffscreen().map(|off| off.as_bool()).unwrap_or(true) {
                    continue;
                }
                let rect = element
                    .CurrentBoundingRectangle()
                    .map_err(|e| format!("password fields: {e}"))?;
                let width = (rect.right - rect.left) as f64;
                let height = (rect.bottom - rect.top) as f64;
                if width > 0.0 && height > 0.0 {
                    rects.push([rect.left as f64, rect.top as f64, width, height]);
                }
            }
        }
        Ok(rects)
    }
}

/// The display under the pointer, or 1 when the pointer cannot be read.
pub fn display_under_pointer(displays: &[freefall_client_core::protocol::DisplayInfo]) -> u32 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT::default();
    // SAFETY: a plain read of the pointer position.
    if unsafe { GetCursorPos(&mut point) }.is_err() {
        return 1;
    }
    displays
        .iter()
        .find(|display| {
            let x = point.x as f64;
            let y = point.y as f64;
            x >= display.origin[0]
                && y >= display.origin[1]
                && x < display.origin[0] + display.width_pt
                && y < display.origin[1] + display.height_pt
        })
        .map(|display| display.id)
        .unwrap_or(1)
}

/// True when the foreground window belongs to an elevated process.
pub fn foreground_is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    // SAFETY: handles opened here are closed before return.
    unsafe {
        let window = GetForegroundWindow();
        if window.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok();
        let _ = CloseHandle(process);
        if !opened {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut written = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut written,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// The real process probe for the frame guard.
pub struct WinProbe;

impl ProcessProbe for WinProbe {
    fn start_time(&self, pid: u32) -> Option<u64> {
        start_time(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_process_has_a_stable_start_time_and_an_exited_one_has_none() {
        let me = std::process::id();
        let t = start_time(me).expect("own start time");
        assert_eq!(start_time(me), Some(t), "the same instance answers the same time");
        assert!(image_path(me).unwrap().to_ascii_lowercase().ends_with(".exe"));

        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        // `child` still holds its handle, so the pid cannot be reused yet:
        // the exited process must answer None anyway. (From public #75.)
        assert_eq!(start_time(pid), None);
        assert_eq!(start_time(0), None);
    }

    #[test]
    fn an_ordinary_window_is_its_own_owner() {
        for w in raw_windows()
            .into_iter()
            .filter(|w| w.class != winlist::FRAME_HOST_CLASS)
            .take(20)
        {
            assert_eq!(owner_of(hwnd(w.hwnd)), (w.pid, w.hwnd));
        }
    }
}
