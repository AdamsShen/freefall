use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use freefall_client_core::safety::EVENT_TAG;
use freefall_windows::hooks::Pumped;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const VK_ESCAPE: u32 = 0x1B;
const DOUBLE_PRESS_WINDOW: Duration = Duration::from_secs(1);

type Action = Arc<dyn Fn(&'static str) + Send + Sync>;

#[derive(Default)]
struct EscapeSequence {
    held: bool,
    last_press: Option<Instant>,
}

impl EscapeSequence {
    fn key_down(&mut self, now: Instant) -> bool {
        if self.held {
            return false;
        }
        self.held = true;
        let triggered = self
            .last_press
            .is_some_and(|last| now.saturating_duration_since(last) <= DOUBLE_PRESS_WINDOW);
        self.last_press = if triggered { None } else { Some(now) };
        triggered
    }

    fn key_up(&mut self) {
        self.held = false;
    }

    fn reset(&mut self) {
        self.held = false;
        self.last_press = None;
    }
}

static SEQUENCE: OnceLock<Mutex<EscapeSequence>> = OnceLock::new();
static TRIGGER: OnceLock<Mutex<Option<Sender<&'static str>>>> = OnceLock::new();
static LOST_REPORTED: AtomicBool = AtomicBool::new(false);

fn sequence() -> &'static Mutex<EscapeSequence> {
    SEQUENCE.get_or_init(|| Mutex::new(EscapeSequence::default()))
}

fn is_user_escape(vk: u32, extra_info: usize) -> bool {
    vk == VK_ESCAPE && extra_info as i64 != EVENT_TAG
}

fn signal_stop(reason: &'static str) {
    if let Some(sink) = TRIGGER.get()
        && let Ok(guard) = sink.lock()
        && let Some(tx) = guard.as_ref()
    {
        let _ = tx.send(reason);
    }
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lparam points to a KBDLLHOOKSTRUCT.
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if is_user_escape(event.vkCode, event.dwExtraInfo) {
            let message = wparam.0 as u32;
            let mut state = sequence().lock().unwrap_or_else(|error| error.into_inner());
            match message {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if state.key_down(Instant::now()) {
                        signal_stop("esc_esc");
                    }
                }
                WM_KEYUP | WM_SYSKEYUP => state.key_up(),
                _ => {}
            }
        }
    }
    // SAFETY: always pass the event on; this monitor never swallows input.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

pub fn spawn(action: Action) -> Result<(), String> {
    let sink = TRIGGER.get_or_init(|| Mutex::new(None));
    *sink.lock().map_err(|_| "emergency stop: trigger sink is poisoned")? = None;
    sequence().lock().unwrap_or_else(|error| error.into_inner()).reset();
    LOST_REPORTED.store(false, Ordering::SeqCst);

    let (trigger_tx, trigger_rx) = mpsc::channel::<&'static str>();
    *sink.lock().map_err(|_| "emergency stop: trigger sink is poisoned")? = Some(trigger_tx);
    thread::Builder::new()
        .name("freefall-emergency-stop".into())
        .spawn(move || {
            while let Ok(reason) = trigger_rx.recv() {
                action(reason);
            }
        })
        .map_err(|error| format!("emergency stop: {error}"))?;

    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    thread::Builder::new()
        .name("freefall-emergency-hook".into())
        .spawn(move || {
            // SAFETY: the hook is installed and removed on this thread, which
            // runs the message loop required by WH_KEYBOARD_LL.
            unsafe {
                let module = GetModuleHandleW(None).ok().map(|module| HINSTANCE(module.0));
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0);
                let hook = match hook {
                    Ok(hook) => {
                        let _ = ready_tx.send(Ok(()));
                        hook
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(format!(
                            "emergency stop: cannot observe the Windows keyboard: {error}"
                        )));
                        return;
                    }
                };
                let mut message = MSG::default();
                loop {
                    match freefall_windows::hooks::pumped(GetMessageW(&mut message, None, 0, 0).0) {
                        Pumped::Message => {
                            let _ = TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                        Pumped::Quit => break,
                        Pumped::Failed => {
                            sequence().lock().unwrap_or_else(|error| error.into_inner()).reset();
                            if !LOST_REPORTED.swap(true, Ordering::SeqCst) {
                                signal_stop("keyboard_monitor_lost");
                            }
                            break;
                        }
                    }
                }
                let _ = UnhookWindowsHookEx(hook);
            }
        })
        .map_err(|error| format!("emergency stop: {error}"))?;
    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "emergency stop: Windows keyboard monitor did not start".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_new_presses_within_one_second_trigger_once() {
        let start = Instant::now();
        let mut sequence = EscapeSequence::default();
        assert!(!sequence.key_down(start));
        sequence.key_up();
        assert!(sequence.key_down(start + Duration::from_millis(800)));
        sequence.key_up();
        assert!(!sequence.key_down(start + Duration::from_millis(850)));
        sequence.key_up();
        assert!(sequence.key_down(start + Duration::from_millis(900)));
    }

    #[test]
    fn slow_presses_and_key_repeat_do_not_trigger() {
        let start = Instant::now();
        let mut sequence = EscapeSequence::default();
        assert!(!sequence.key_down(start));
        assert!(!sequence.key_down(start + Duration::from_millis(100)));
        assert!(!sequence.key_down(start + Duration::from_millis(900)));
        sequence.key_up();
        assert!(!sequence.key_down(start + Duration::from_millis(1900)));
        sequence.key_up();
        assert!(sequence.key_down(start + Duration::from_millis(2400)));
    }

    #[test]
    fn stale_first_press_is_replaced_by_the_next_fresh_press() {
        let start = Instant::now();
        let mut sequence = EscapeSequence::default();
        assert!(!sequence.key_down(start));
        sequence.key_up();
        assert!(!sequence.key_down(start + Duration::from_millis(1200)));
        sequence.key_up();
        assert!(sequence.key_down(start + Duration::from_millis(1500)));
    }

    #[test]
    fn reset_forgets_an_incomplete_pair() {
        let start = Instant::now();
        let mut sequence = EscapeSequence::default();
        assert!(!sequence.key_down(start));
        sequence.reset();
        assert!(!sequence.key_down(start + Duration::from_millis(100)));
    }

    #[test]
    fn freefall_generated_escape_does_not_count_as_a_user_press() {
        assert!(is_user_escape(VK_ESCAPE, 0));
        assert!(!is_user_escape(VK_ESCAPE, EVENT_TAG as usize));
        assert!(!is_user_escape(0x41, 0));
    }
}
