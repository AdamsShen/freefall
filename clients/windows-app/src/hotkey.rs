use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use freefall_windows::keys::{Vk, virtual_key};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use crate::runtime::ControllerClient;

fn keys(spec: &str) -> Result<Vec<u16>, String> {
    let keys: Result<Vec<_>, _> = spec
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| match virtual_key(part)? {
            Vk::Code(code) => Ok(code),
            Vk::NeedsLayout(_) => Err(format!("hotkey needs an unsupported layout key: {part}")),
        })
        .collect();
    let keys = keys?;
    if keys.is_empty() {
        return Err("hotkey is empty".into());
    }
    Ok(keys)
}

fn is_down(keys: &[u16]) -> bool {
    keys.iter()
        .all(|key| unsafe { GetAsyncKeyState(i32::from(*key)) as u16 & 0x8000 != 0 })
}

pub fn spawn(client: ControllerClient, spec: &str) -> Result<(), String> {
    let keys = Arc::new(keys(spec)?);
    client.log("hotkey_worker_started", spec)?;
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    thread::Builder::new()
        .name("freefall-poc-hotkey".into())
        .spawn(move || {
            let mut was_down = false;
            while !thread_stop.load(Ordering::Relaxed) {
                let down = is_down(&keys);
                if down != was_down {
                    let _ = client.set_hotkey(down);
                    was_down = down;
                }
                thread::sleep(Duration::from_millis(20));
            }
        })
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::keys;

    #[test]
    fn parses_hold_to_talk_shortcut() {
        assert_eq!(keys("ctrl+shift+space").unwrap(), vec![0xA2, 0xA0, 0x20]);
    }

    #[test]
    fn refuses_empty_shortcut() {
        assert!(keys("").is_err());
    }
}
