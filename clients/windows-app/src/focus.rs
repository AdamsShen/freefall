//! Which window has the keyboard.
//!
//! Drive mode posts system input, so the keys land in whatever window is
//! in front. The Freefall window is in front while the user reads a
//! confirmation card, so approving one has to give the keyboard back to
//! the app the agent works in: otherwise the first `type` after the
//! approval goes into Freefall's own window.
//!
//! The app that had the keyboard is remembered when the Freefall window
//! comes up. When nothing was remembered, the window directly below
//! Freefall's in the z-order is the one that was in front before it.
//!
//! Windows will not let a process take the foreground away from another
//! process on a whim ("the foreground lock"), so a plain
//! `SetForegroundWindow` often returns true and changes nothing. The
//! documented way around it is to attach our thread's input queue to the
//! foreground window's thread, take the foreground, and detach again
//! (`AttachThreadInput` + `BringWindowToTop` + `SetForegroundWindow`).
//!
//! The keyboard does not go to the foreground window, it goes to the
//! focused child of it. A window that loses the foreground loses that
//! child focus too, and taking the foreground back does not always give
//! it back: the keys would then go to the window itself, which ignores
//! them, and the type would be lost without a word. So the child that
//! had the focus is remembered with the window and given the focus back
//! with it.
//!
//! The reading of the focus and the giving back of it live in the
//! Windows client crate (`freefall_windows::win::focus`), because the
//! input backend needs the same reading: it has to know where the
//! keyboard belongs before it posts a line.

use std::sync::Mutex;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDPREV, GetForegroundWindow, GetWindow, GetWindowThreadProcessId};

/// The window and the focused child of it that the keyboard belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyboardTarget {
    /// The window that was in front.
    pub window: isize,
    /// The child of it that had the focus: the control the keys went to.
    /// None when the window itself had the focus.
    pub child: Option<isize>,
}

impl KeyboardTarget {
    /// Where the keyboard is right now.
    pub fn current() -> Option<KeyboardTarget> {
        freefall_windows::win::focus::KeyboardTarget::current().map(|target| KeyboardTarget {
            window: target.window,
            child: target.child,
        })
    }
}

/// The window the keyboard belongs to.
#[derive(Default)]
pub struct FocusKeeper {
    /// The app that was in front before Freefall took the keyboard.
    previous: Mutex<Option<isize>>,
    /// The child of that window that had the focus: the control the keys
    /// went to. The window alone is not enough: a window that comes back
    /// to the foreground without its focused child gets the keys
    /// nowhere.
    child: Mutex<Option<isize>>,
}

impl FocusKeeper {
    /// Where the keyboard is right now: the window in front and the child
    /// of it that has the focus.
    ///
    /// This is what the agent is about to type into: the client reads it
    /// just before it posts a Drive line, so the approval after a
    /// confirmation can hand the keyboard back to exactly that window
    /// instead of guessing which one was in front before Freefall's
    /// window came up.
    pub fn keyboard_target(&self) -> Option<KeyboardTarget> {
        KeyboardTarget::current()
    }

    /// Remember this window and its focused child as the app the keyboard
    /// belongs to. Used just before a Drive line is posted: the window in
    /// front then is the app the agent is working in.
    pub fn remember_target(&self, target: KeyboardTarget) {
        if let Ok(mut previous) = self.previous.lock() {
            *previous = Some(target.window);
        }
        if let Ok(mut child) = self.child.lock() {
            *child = target.child;
        }
    }

    /// The window and the focused child the keyboard was last seen in.
    /// None when nothing was remembered yet.
    pub fn remembered_target(&self) -> Option<KeyboardTarget> {
        let window = (*self.previous.lock().ok()?)?;
        let child = *self.child.lock().ok()?;
        Some(KeyboardTarget { window, child })
    }
}

impl FocusKeeper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Remember the app in front, so it can get the keyboard back. A
    /// window of Freefall's own is never remembered: that is the window
    /// that has to give the keyboard away, not the one that takes it.
    pub fn remember(&self, own: Option<isize>) {
        // SAFETY: a plain query for the foreground window.
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        if front == 0 {
            return;
        }
        // The overlay is a window of ours too, and it is full screen and
        // always on top: it is never the app the agent works in. When one
        // of our windows is in front, the app to remember is the first
        // other process below it in the z-order.
        let candidate = if process_of(front) == Some(our_process()) {
            below(own)
        } else {
            Some(front)
        };
        if let Some(candidate) = candidate
            && let Ok(mut previous) = self.previous.lock()
        {
            *previous = Some(candidate);
        }
        // The child that had the focus, so it can get it back.
        let child = match candidate {
            Some(window) => freefall_windows::win::focus::focused_child_of(window),
            None => None,
        };
        if let Ok(mut remembered) = self.child.lock() {
            *remembered = child;
        }
    }

    /// Give the keyboard back to the app that had it, and say whether it
    /// went. The app stays visible: only the keyboard moves.
    pub fn restore(&self, own: Option<isize>) -> bool {
        let candidate = self
            .previous
            .lock()
            .ok()
            .and_then(|previous| *previous)
            .or_else(|| below(own));
        let Some(candidate) = candidate else {
            return false;
        };
        if !freefall_windows::win::focus::take_front(candidate) {
            return false;
        }
        if !self.restore_child(HWND(candidate as *mut _)) {
            return false;
        }
        // The app had the focus back, but Windows hands it over
        // asynchronously: the control takes the focus a moment later.
        // The approved line is sent right away, so the keyboard is
        // left alone until the focus really settled, or the first
        // character falls into the gap.
        if let Some(target) = self.remembered_target() {
            freefall_windows::win::focus::settle(&freefall_windows::win::focus::KeyboardTarget {
                window: target.window,
                child: target.child,
            });
        }
        true
    }

    /// Forget the remembered app (the session ended, or the user moved on).
    pub fn forget(&self) {
        if let Ok(mut previous) = self.previous.lock() {
            *previous = None;
        }
        if let Ok(mut child) = self.child.lock() {
            *child = None;
        }
    }

    /// Give the keyboard back to the control that had it, not only to the
    /// window that had it. The window is in front now; the child has to
    /// get the focus back too, or the keys go to the window and are lost.
    ///
    /// `SetFocus` only works on the thread that owns the window, so the
    /// input queues are attached for the call (the same way around the
    /// foreground lock).
    fn restore_child(&self, target: HWND) -> bool {
        let Ok(mut child) = self.child.lock() else {
            return true;
        };
        let Some(child) = *child else {
            // Nothing was remembered: the window keeps the keyboard and
            // the app decides where the keys go, as before.
            return true;
        };
        freefall_windows::win::focus::restore_child(&freefall_windows::win::focus::KeyboardTarget {
            window: target.0 as isize,
            child: Some(child),
        })
    }
}

/// The process that owns the window, or None when the window is gone.
fn process_of(window: isize) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: a plain query; the handle came from the system.
    let thread = unsafe { GetWindowThreadProcessId(HWND(window as *mut _), Some(&mut pid)) };
    (thread != 0 && pid != 0).then_some(pid)
}

/// This process's id.
fn our_process() -> u32 {
    // SAFETY: a plain query for our own process.
    unsafe { GetCurrentProcessId() }
}

/// Whether the window really is the one in front. `SetForegroundWindow` may
/// report success and leave another window there.
fn is_front(window: HWND) -> bool {
    // SAFETY: a plain query on a window handle from the system.
    unsafe { GetForegroundWindow() }.0 == window.0
}

/// Whether the window is in front, waiting a moment for it: Windows
/// activates a window asynchronously, so the check right after
/// `SetForegroundWindow` can still see the old window. A false answer
/// here would log a failed restore for a focus that did move.
fn wait_for_front(window: HWND) -> bool {
    for _ in 0..10 {
        if is_front(window) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// The window directly below Freefall's own in the z-order: the one that
/// was in front before it.
fn below(own: Option<isize>) -> Option<isize> {
    let own = own?;
    let mut current = own;
    // The z-order below the Freefall window: the first window of another
    // process is the app the user was in. Freefall's own overlay sits in
    // the same stack and is skipped.
    for _ in 0..64 {
        // SAFETY: a plain query on a window handle the app owns.
        let next = unsafe { GetWindow(HWND(current as *mut _), GW_HWNDPREV) }
            .map(|h| h.0 as isize)
            .unwrap_or(0);
        if next == 0 {
            return None;
        }
        if process_of(next) != Some(our_process()) {
            return Some(next);
        }
        current = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_focus_keeper_forgets_what_it_remembered() {
        let keeper = FocusKeeper::new();
        keeper.remember(Some(1));
        keeper.forget();
        // Nothing was remembered, so restoring falls back to the z-order
        // and, with no window of our own either, it reports no change.
        assert!(!keeper.restore(None));
    }
}
