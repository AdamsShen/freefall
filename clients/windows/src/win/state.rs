//! What this client reports about the machine (`client.state`).
//!
//! The Mac client publishes the app in front, the pointer and the keys it
//! holds (app/Sources/FreefallClient/ClientSession.swift, `publishState`).
//! Windows can say the same: the foreground window names its process, and
//! the pointer and the held keys are already known to the input backend.
//!
//! What may leave the client is decided by the session, not here
//! (`privacy::frontmost_for_wire`): this backend answers honestly and the
//! session keeps another app's name to itself.

use freefall_client_core::backend::SystemState;
use freefall_client_core::privacy::FrontmostApp;
use freefall_client_core::protocol::AxFocus;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::uia;
use crate::win::probe;

/// The app in front, the pointer, and the focused element.
pub struct WinState {
    /// UI Automation, made once: the focus is read every half second, and
    /// a new COM client each time would cost more than the read.
    uia: Option<IUIAutomation>,
}

impl WinState {
    pub fn new() -> Result<WinState, String> {
        // SAFETY: COM is initialized (MTA) by win::init.
        let uia: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.map_err(|error| {
                format!("uia: the focused element cannot be read: {error}")
            })?;
        Ok(WinState { uia: Some(uia) })
    }
}

impl SystemState for WinState {
    fn frontmost(&mut self) -> Option<FrontmostApp> {
        // SAFETY: a plain query; the handle is checked for null below.
        let window = unsafe { GetForegroundWindow() };
        if window.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        // SAFETY: a plain query on the foreground window.
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid == 0 {
            return None;
        }
        let start_time = probe::start_time(pid)?;
        // The name of the app in front: the name the user calls it, the
        // same one `open` reports for the app it started.
        let name = super::appindex::display_name_for_pid(pid)?;
        Some(FrontmostApp {
            binding: freefall_client_core::privacy::TargetBinding { pid, start_time },
            name,
        })
    }

    fn pointer(&mut self) -> Option<(f64, f64)> {
        let mut cursor = windows::Win32::Foundation::POINT::default();
        // SAFETY: a plain query; the result is checked for use below.
        if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor) }.is_err() {
            return None;
        }
        Some((cursor.x as f64, cursor.y as f64))
    }

    /// The element with keyboard focus, as the Mac client reports it:
    /// the role and the name, never a value.
    ///
    /// UI Automation knows the focused element of the whole desktop. Its
    /// role says what Space or Return would press ("field", "button",
    /// "checkbox"), and its name says which one. The brain's safety gate
    /// needs both: without them a line that types a space or a line break
    /// lands on something nobody can name, and the gate asks every time.
    fn focus(&mut self) -> Option<AxFocus> {
        let uia = self.uia.as_ref()?;
        // SAFETY: GetFocusedElement on this thread's UIA client.
        let element = unsafe { uia.GetFocusedElement() }.ok()?;
        // SAFETY: property reads on the focused element.
        let (control_type, name) = unsafe {
            (
                element.CurrentControlType().map(|c| c.0).unwrap_or(0),
                element.CurrentName().map(|s| s.to_string()).unwrap_or_default(),
            )
        };
        if control_type == 0 {
            return None;
        }
        let role = uia::role(control_type);
        // A group or a window is not something a key presses: the focus
        // report names nothing, so it is not a report at all.
        if role == "group" || role == "window" {
            return None;
        }
        Some(AxFocus {
            role: role.to_string(),
            title: name.chars().take(200).collect(),
            context: None,
            after_cmd: None,
        })
    }
}

