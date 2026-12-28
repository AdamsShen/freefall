//! Which window and which control the keyboard belongs to.
//!
//! The keyboard does not go to the foreground window, it goes to the
//! focused child of it. A window that loses the foreground loses that
//! child focus too, and taking the foreground back does not always give
//! it back: the keys would then go to the window itself, which ignores
//! them, and the type would be lost without a word.
//!
//! So the window and its focused child are read before a Drive line is
//! posted, and given back before the next one: a confirmation card
//! holds a line back, and the approved line has to land in the control
//! the agent was working in.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, SetForegroundWindow,
    GUITHREADINFO,
};

/// The window in front and the child of it that has the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyboardTarget {
    /// The window that was in front.
    pub window: isize,
    /// The child of it that had the focus: the control the keys go to.
    /// None when the window itself had the focus.
    pub child: Option<isize>,
}

impl KeyboardTarget {
    /// Where the keyboard is right now.
    pub fn current() -> Option<KeyboardTarget> {
        // SAFETY: a plain query for the foreground window.
        let window = unsafe { GetForegroundWindow() }.0 as isize;
        if window == 0 {
            return None;
        }
        Some(KeyboardTarget {
            window,
            child: focused_child_of(window),
        })
    }
}

/// The child window of `window` that has the keyboard focus, if any.
/// The focus is a property of the thread, so it is read from the
/// thread that owns the window.
pub fn focused_child_of(window: isize) -> Option<isize> {
    // SAFETY: a plain query; the handle came from the system.
    let thread = unsafe { GetWindowThreadProcessId(HWND(window as *mut _), None) };
    if thread == 0 {
        return None;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct is filled in by the call, and its size is in it.
    if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_err() {
        return None;
    }
    let focus = info.hwndFocus.0 as isize;
    if focus == 0 || focus == window {
        return None;
    }
    Some(focus)
}

/// Give the keyboard back to the control that had it, not only to the
/// window that had it. The window is in front now; the child has to get
/// the focus back too, or the keys go to the window and are lost.
///
/// `SetFocus` only works on the thread that owns the window, so the
/// input queues are attached for the call (the same way around the
/// foreground lock).
pub fn restore_child(target: &KeyboardTarget) -> bool {
    let Some(child) = target.child else {
        // Nothing was remembered: the window keeps the keyboard and the
        // app decides where the keys go, as before.
        return true;
    };
    // SAFETY: the handle came from the system, and the window it belongs
    // to is checked below.
    let target_thread = unsafe { GetWindowThreadProcessId(HWND(target.window as *mut _), None) };
    // SAFETY: a plain query for our own thread.
    let our_thread = unsafe { GetCurrentThreadId() };
    if target_thread == 0 || target_thread == our_thread {
        return true;
    }
    // SAFETY: attaching two input queues and detaching them again. The
    // pair is always detached, even when the calls below fail.
    unsafe {
        if !AttachThreadInput(our_thread, target_thread, true).as_bool() {
            return false;
        }
        let _ = SetFocus(Some(HWND(child as *mut _)));
        let _ = AttachThreadInput(our_thread, target_thread, false);
    }
    // The call above is only worth anything if the child really has the
    // focus afterwards.
    focused_child_of(target.window) == Some(child)
}

/// Give the focus a moment to settle after it was given back.
///
/// Windows activates a window asynchronously: `SetForegroundWindow`
/// returns while the target app is still working out that it is in
/// front, and the control only takes the focus a moment later. A line
/// of keys posted in that gap is accepted by the window and dropped:
/// the first character is lost without a word. So the focus is checked
/// until it really is where it was asked to be, and the keyboard is
/// left alone for a moment afterwards so the app can catch up.
pub fn settle(target: &KeyboardTarget) {
    // The focus has to be where it was asked to be. It usually is
    // already; when it is not, the app is still activating and the
    // line waits for it.
    for _ in 0..20 {
        if focused_child_of(target.window) == target.child {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // The app had the focus, but it may still be processing the
    // activation. A short quiet period here keeps the first character
    // of the line from falling into that gap.
    std::thread::sleep(std::time::Duration::from_millis(60));
}

/// Bring a window back to the front, and say whether it really is in
/// front afterwards.
///
/// Windows will not let a process take the foreground away from another
/// process on a whim ("the foreground lock"), so a plain
/// `SetForegroundWindow` often returns true and changes nothing. The
/// documented way around it is to attach our thread's input queue to the
/// foreground window's thread, take the foreground, and detach again
/// (`AttachThreadInput` + `BringWindowToTop` + `SetForegroundWindow`).
/// Activating a window is asynchronous, so the check waits for it.
pub fn take_front(window: isize) -> bool {
    // SAFETY: the handle came from the system; a stale window does
    // nothing.
    let target = HWND(window as *mut _);
    if unsafe { SetForegroundWindow(target) }.as_bool() && wait_for_front(target) {
        return true;
    }
    // The foreground lock said no. Attach our input queue to the
    // foreground window's thread: from inside that queue the foreground
    // may be given away.
    // SAFETY: a plain query; the handle is checked for null below.
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.0.is_null() {
        return false;
    }
    // SAFETY: a plain query; the thread id is checked below.
    let foreground_thread = unsafe { GetWindowThreadProcessId(foreground, None) };
    // SAFETY: a plain query for our own thread.
    let our_thread = unsafe { GetCurrentThreadId() };
    if foreground_thread == 0 || foreground_thread == our_thread {
        return false;
    }
    // SAFETY: attaching two input queues and detaching them again.
    // The pair is always detached, even when the calls below fail.
    unsafe {
        if !AttachThreadInput(our_thread, foreground_thread, true).as_bool() {
            return false;
        }
        let _ = BringWindowToTop(target);
        let moved = SetForegroundWindow(target).as_bool();
        let _ = AttachThreadInput(our_thread, foreground_thread, false);
        moved && wait_for_front(target)
    }
}

/// Whether the window really is the one in front. `SetForegroundWindow`
/// may report success and leave another window there.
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
