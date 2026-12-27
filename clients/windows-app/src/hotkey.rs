use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};

use crate::runtime::ControllerClient;
use crate::shortcuts::{ShortcutSettings, ShortcutSpec, ShortcutStore};

type Action = Arc<dyn Fn() + Send + Sync>;

fn is_down(keys: &[u16]) -> bool {
    keys.iter()
        .all(|key| unsafe { GetAsyncKeyState(i32::from(*key)) as u16 & 0x8000 != 0 })
}

fn probe(spec: &ShortcutSpec, role: &str, id: i32) -> Result<(), String> {
    let modifiers = HOT_KEY_MODIFIERS(spec.modifiers) | MOD_NOREPEAT;
    let registered = unsafe { RegisterHotKey(None, id, modifiers, u32::from(spec.main)) };
    if registered.is_err() {
        return Err(format!(
            "{role} shortcut {} is already used by Windows or another application",
            spec.canonical
        ));
    }
    let _ = unsafe { UnregisterHotKey(None, id) };
    Ok(())
}

pub fn check_registration(settings: &ShortcutSettings, previous: &ShortcutSettings) -> Result<(), String> {
    if settings.talk != previous.talk {
        let talk = ShortcutSpec::parse(&settings.talk, "talk")?;
        probe(&talk, "talk", 0x4F01)?;
    }
    if settings.stop != previous.stop
        && let Some(stop) = settings.stop.as_deref()
    {
        probe(&ShortcutSpec::parse(stop, "stop")?, "stop", 0x4F02)?;
    }
    if settings.open != previous.open
        && let Some(open) = settings.open.as_deref()
    {
        probe(&ShortcutSpec::parse(open, "open")?, "open", 0x4F03)?;
    }
    Ok(())
}

struct ActiveShortcuts {
    talk: ShortcutSpec,
    stop: Option<ShortcutSpec>,
    open: Option<ShortcutSpec>,
}

impl ActiveShortcuts {
    fn parse(settings: &ShortcutSettings) -> Result<Self, String> {
        Ok(Self {
            talk: ShortcutSpec::parse(&settings.talk, "talk")?,
            stop: settings
                .stop
                .as_deref()
                .map(|spec| ShortcutSpec::parse(spec, "stop"))
                .transpose()?,
            open: settings
                .open
                .as_deref()
                .map(|spec| ShortcutSpec::parse(spec, "open"))
                .transpose()?,
        })
    }
}

fn trigger(action: &Action, name: &'static str) {
    let action = Arc::clone(action);
    let _ = thread::Builder::new().name(name.into()).spawn(move || action());
}

pub fn spawn(
    client: ControllerClient,
    store: Arc<ShortcutStore>,
    stop_action: Action,
    open_action: Action,
) -> Result<(), String> {
    let initial = store.current();
    let mut active = ActiveShortcuts::parse(&initial)?;
    client.log(
        "shortcut_worker_started",
        format!(
            "talk={}; stop={}; open={}",
            active.talk.canonical,
            active
                .stop
                .as_ref()
                .map(|spec| spec.canonical.as_str())
                .unwrap_or("none"),
            active
                .open
                .as_ref()
                .map(|spec| spec.canonical.as_str())
                .unwrap_or("none")
        ),
    )?;

    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    thread::Builder::new()
        .name("freefall-hotkeys".into())
        .spawn(move || {
            let mut settings = initial;
            let mut talk_down = is_down(&active.talk.keys);
            let mut stop_down = active.stop.as_ref().is_some_and(|spec| is_down(&spec.keys));
            let mut open_down = active.open.as_ref().is_some_and(|spec| is_down(&spec.keys));

            while !thread_stop.load(Ordering::Relaxed) {
                let next_settings = store.current();
                if next_settings != settings {
                    if let Ok(next) = ActiveShortcuts::parse(&next_settings) {
                        active = next;
                        settings = next_settings;
                        talk_down = is_down(&active.talk.keys);
                        stop_down = active.stop.as_ref().is_some_and(|spec| is_down(&spec.keys));
                        open_down = active.open.as_ref().is_some_and(|spec| is_down(&spec.keys));
                    }
                }

                let next_talk_down = is_down(&active.talk.keys);
                if next_talk_down != talk_down {
                    let _ = client.set_hotkey(next_talk_down);
                    let _ = client.log("shortcut_talk_changed", if next_talk_down { "down" } else { "up" });
                    talk_down = next_talk_down;
                }

                let next_stop_down = active.stop.as_ref().is_some_and(|spec| is_down(&spec.keys));
                if next_stop_down && !stop_down {
                    trigger(&stop_action, "freefall-hotkey-stop");
                }
                stop_down = next_stop_down;

                let next_open_down = active.open.as_ref().is_some_and(|spec| is_down(&spec.keys));
                if next_open_down && !open_down {
                    trigger(&open_action, "freefall-hotkey-open");
                }
                open_down = next_open_down;
                thread::sleep(Duration::from_millis(20));
            }
        })
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hold_to_talk_shortcut_into_pollable_keys() {
        let spec = ShortcutSpec::parse("ctrl+shift+space", "talk").unwrap();
        assert_eq!(spec.keys, vec![0xA2, 0xA0, 0x20]);
        assert_eq!(spec.main, 0x20);
        assert_eq!(spec.canonical, "ctrl+shift+space");
    }

    #[test]
    fn refuses_empty_or_modifier_only_shortcuts() {
        assert!(ShortcutSpec::parse("", "talk").is_err());
        assert!(ShortcutSpec::parse("ctrl+shift", "talk").is_err());
    }
}
