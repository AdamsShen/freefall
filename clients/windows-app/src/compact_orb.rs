use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::runtime::{AnswerInsertUi, AppSnapshot};
use crate::{AppState, ConnectionSettings};

pub const ORB_WINDOW: &str = "orb";
pub const ORB_LOGICAL_SIZE: f64 = 88.0;

const POSITION_FILE: &str = "compact-orb.json";
const POSITION_VERSION: u32 = 1;
const MAX_POSITION_BYTES: u64 = 512;
const EDGE_MARGIN: i32 = 12;
const DEFAULT_MARGIN: i32 = 24;

const MENU_MODE_DRY_RUN: &str = "orb_mode_dry_run";
const MENU_MODE_GUIDE: &str = "orb_mode_guide";
const MENU_MODE_DRIVE: &str = "orb_mode_drive";
const MENU_MODE_BACKGROUND: &str = "orb_mode_background";
const MENU_LIVE: &str = "orb_live_toggle";
const MENU_STOP: &str = "orb_stop";
const MENU_RESTORE: &str = "orb_restore";
const MENU_QUIT: &str = "orb_quit";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrbMenuLabels {
    pub status: String,
    pub mode_dry_run: String,
    pub mode_guide: String,
    pub mode_drive: String,
    pub mode_background: String,
    pub live: String,
    pub stop: String,
    pub restore: String,
    pub quit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct PositionRecord {
    version: u32,
    x: i32,
    y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrbPosition {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

struct WriterState {
    pending: Option<OrbPosition>,
    dirty: bool,
}

#[derive(Clone)]
pub struct PositionStore {
    path: PathBuf,
    state: Arc<Mutex<WriterState>>,
    writer_started: Arc<AtomicBool>,
}

impl PositionStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_ORB_POSITION_PATH") {
            return PathBuf::from(path);
        }
        crate::history::HistoryStore::default_path().with_file_name(POSITION_FILE)
    }

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            state: Arc::new(Mutex::new(WriterState {
                pending: None,
                dirty: false,
            })),
            writer_started: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn load(&self) -> Option<OrbPosition> {
        read_position(&self.path)
    }

    pub fn last_known(&self) -> Option<OrbPosition> {
        self.state.lock().unwrap_or_else(|error| error.into_inner()).pending
    }

    pub fn schedule_save(&self, position: OrbPosition) {
        {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            if state.pending == Some(position) {
                return;
            }
            state.pending = Some(position);
            state.dirty = true;
        }
        if self.writer_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = self.clone();
        let _ = thread::Builder::new()
            .name("freefall-orb-position".into())
            .spawn(move || {
                loop {
                    thread::sleep(Duration::from_millis(140));
                    let pending = {
                        let mut state = store.state.lock().unwrap_or_else(|error| error.into_inner());
                        if !state.dirty {
                            continue;
                        }
                        state.dirty = false;
                        state.pending
                    };
                    if let Some(position) = pending {
                        let _ = write_position(&store.path, position);
                    }
                }
            });
    }

    pub fn save_now(&self, position: OrbPosition) {
        {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.pending = Some(position);
            state.dirty = false;
        }
        let _ = write_position(&self.path, position);
    }
}

fn read_position(path: &Path) -> Option<OrbPosition> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_POSITION_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let record: PositionRecord = serde_json::from_slice(&bytes).ok()?;
    (record.version == POSITION_VERSION).then_some(OrbPosition {
        x: record.x,
        y: record.y,
    })
}

fn write_position(path: &Path, position: OrbPosition) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create orb position folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&PositionRecord {
        version: POSITION_VERSION,
        x: position.x,
        y: position.y,
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| format!("could not save orb position: {error}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| format!("could not replace orb position: {error}"))?;
    }
    fs::rename(&temporary, path).map_err(|error| format!("could not finish saving orb position: {error}"))
}

pub fn clamp_position(
    position: OrbPosition,
    orb_width: i32,
    orb_height: i32,
    monitors: &[WorkArea],
    margin: i32,
) -> OrbPosition {
    if monitors.is_empty() {
        return OrbPosition {
            x: margin.max(0),
            y: margin.max(0),
        };
    }
    let width = i64::from(orb_width.max(1));
    let height = i64::from(orb_height.max(1));
    let center_x = i64::from(position.x) + width / 2;
    let center_y = i64::from(position.y) + height / 2;
    let selected = monitors
        .iter()
        .find(|area| {
            let left = i64::from(area.x);
            let top = i64::from(area.y);
            let right = left + i64::from(area.width);
            let bottom = top + i64::from(area.height);
            center_x >= left && center_x < right && center_y >= top && center_y < bottom
        })
        .copied()
        .unwrap_or_else(|| {
            monitors
                .iter()
                .copied()
                .min_by_key(|area| distance_squared(center_x, center_y, *area))
                .expect("monitors checked non-empty")
        });
    let left = i64::from(selected.x);
    let top = i64::from(selected.y);
    let right = left + i64::from(selected.width);
    let bottom = top + i64::from(selected.height);
    let margin = i64::from(margin.max(0));
    OrbPosition {
        x: axis_clamp(center_x - width / 2, left, right, width, margin),
        y: axis_clamp(center_y - height / 2, top, bottom, height, margin),
    }
}

fn axis_clamp(value: i64, start: i64, end: i64, item: i64, margin: i64) -> i32 {
    let minimum = start + margin;
    let maximum = end - item - margin;
    let result = if maximum < minimum {
        start + (end - start - item) / 2
    } else {
        value.clamp(minimum, maximum)
    };
    result.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn distance_squared(x: i64, y: i64, area: WorkArea) -> i128 {
    let left = i64::from(area.x);
    let top = i64::from(area.y);
    let right = left + i64::from(area.width);
    let bottom = top + i64::from(area.height);
    let nearest_x = x.clamp(left, right);
    let nearest_y = y.clamp(top, bottom);
    let dx = i128::from(x - nearest_x);
    let dy = i128::from(y - nearest_y);
    dx * dx + dy * dy
}

pub fn default_position(orb_width: i32, orb_height: i32, area: WorkArea, margin: i32) -> OrbPosition {
    let position = OrbPosition {
        x: area
            .x
            .saturating_add(area.width as i32)
            .saturating_sub(orb_width.max(1))
            .saturating_sub(margin),
        y: area
            .y
            .saturating_add(area.height as i32)
            .saturating_sub(orb_height.max(1))
            .saturating_sub(margin),
    };
    clamp_position(position, orb_width, orb_height, &[area], margin.min(EDGE_MARGIN))
}

fn live_active(snapshot: &AppSnapshot) -> bool {
    crate::live_mode_active(snapshot)
}

fn live_checked(snapshot: &AppSnapshot) -> bool {
    !matches!(
        snapshot.live.phase,
        crate::live::LivePhase::Off | crate::live::LivePhase::Failed
    )
}

fn menu_stop_enabled(snapshot: &AppSnapshot) -> bool {
    snapshot.pending_confirm.is_some()
        || live_checked(snapshot)
        || snapshot
            .current_task
            .as_ref()
            .is_some_and(|task| matches!(task.state.as_str(), "active" | "queued"))
        || snapshot.voice_input_active
        || snapshot.orb_voice_down
        || snapshot.hotkey_down
        || snapshot.answer_insert == AnswerInsertUi::Inserting
}

fn work_areas(window: &WebviewWindow) -> tauri::Result<Vec<WorkArea>> {
    Ok(window
        .available_monitors()?
        .into_iter()
        .map(|monitor| {
            let area = monitor.work_area();
            WorkArea {
                x: area.position.x,
                y: area.position.y,
                width: area.size.width,
                height: area.size.height,
            }
        })
        .collect())
}

fn position_from_window(window: &WebviewWindow) -> Option<OrbPosition> {
    window.outer_position().ok().map(|position| OrbPosition {
        x: position.x,
        y: position.y,
    })
}

fn remember_position(window: &WebviewWindow, state: &AppState) {
    if let Some(position) = position_from_window(window) {
        state.orb_position.save_now(position);
    }
}

pub fn hide_for_main(app: &AppHandle, _state: &AppState) {
    if let Some(orb) = app.get_webview_window(ORB_WINDOW) {
        let _ = orb.hide();
    }
}

pub fn save_on_exit(app: &AppHandle, state: &AppState) {
    let _ = app;
    if let Some(position) = state.orb_position.last_known() {
        state.orb_position.save_now(position);
    }
}

fn ensure_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    if let Some(window) = app.get_webview_window(ORB_WINDOW) {
        return Ok(window);
    }
    WebviewWindowBuilder::new(app, ORB_WINDOW, WebviewUrl::App("orb.html".into()))
        .title("Freefall")
        .inner_size(ORB_LOGICAL_SIZE, ORB_LOGICAL_SIZE)
        .min_inner_size(ORB_LOGICAL_SIZE, ORB_LOGICAL_SIZE)
        .max_inner_size(ORB_LOGICAL_SIZE, ORB_LOGICAL_SIZE)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .on_menu_event(|window, event| {
            let event_id = event.id().as_ref().to_string();
            let app = window.app_handle().clone();
            let _ = thread::Builder::new()
                .name("freefall-orb-menu-action".into())
                .spawn(move || {
                    let state = app.state::<AppState>().inner().clone();
                    if let Err(error) = handle_menu_event(&app, &state, &event_id) {
                        let _ = state.controller.log("orb_menu_failed", format!("{event_id}: {error}"));
                    }
                });
        })
        .build()
        .map_err(|error| format!("could not create the floating orb: {error}"))
}

pub fn show(app: &AppHandle, state: &AppState) -> Result<(), String> {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    let orb = ensure_window(app)?;
    let size = orb
        .outer_size()
        .or_else(|_| orb.inner_size())
        .unwrap_or(tauri::PhysicalSize::new(
            (ORB_LOGICAL_SIZE * orb.scale_factor().unwrap_or(1.0)).round() as u32,
            (ORB_LOGICAL_SIZE * orb.scale_factor().unwrap_or(1.0)).round() as u32,
        ));
    let width = i32::try_from(size.width).unwrap_or(i32::MAX).max(1);
    let height = i32::try_from(size.height).unwrap_or(i32::MAX).max(1);
    let areas = work_areas(&orb).unwrap_or_default();
    let primary = orb
        .primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| {
            let area = monitor.work_area();
            WorkArea {
                x: area.position.x,
                y: area.position.y,
                width: area.size.width,
                height: area.size.height,
            }
        })
        .or_else(|| areas.first().copied());
    let saved = state.orb_position.load();
    let desired = saved.unwrap_or_else(|| {
        primary
            .map(|area| default_position(width, height, area, DEFAULT_MARGIN))
            .unwrap_or(OrbPosition {
                x: DEFAULT_MARGIN,
                y: DEFAULT_MARGIN,
            })
    });
    let position = clamp_position(desired, width, height, &areas, EDGE_MARGIN);
    orb.set_position(PhysicalPosition::new(position.x, position.y))
        .map_err(|error| format!("could not position the floating orb: {error}"))?;
    orb.show()
        .map_err(|error| format!("could not show the floating orb: {error}"))?;
    orb.set_always_on_top(true)
        .map_err(|error| format!("could not keep the floating orb on top: {error}"))?;
    let _ = state.controller.log(
        "orb_shown",
        format!(
            "x={};y={};width={width};height={height};restored={}",
            position.x,
            position.y,
            saved.is_some()
        ),
    );
    Ok(())
}

pub fn restore_main(app: &AppHandle, state: &AppState) -> Result<(), String> {
    if let Some(orb) = app.get_webview_window(ORB_WINDOW) {
        remember_position(&orb, state);
    }
    hide_for_main(app, state);
    crate::show_main_window(app, state, false).map_err(|error| format!("could not restore Freefall: {error}"))
}

fn schedule_restore_main(app: &AppHandle, state: &AppState) {
    let handle = app.clone();
    let state = state.clone();
    let _ = thread::Builder::new()
        .name("freefall-orb-restore".into())
        .spawn(move || {
            if let Err(error) = restore_main(&handle, &state) {
                let _ = state.controller.log("orb_restore_failed", error);
            }
        });
}

pub fn start_drag(app: &AppHandle) -> Result<(), String> {
    let orb = app
        .get_webview_window(ORB_WINDOW)
        .ok_or_else(|| "the floating orb is unavailable".to_string())?;
    orb.start_dragging()
        .map_err(|error| format!("could not drag the floating orb: {error}"))
}

pub fn show_context_menu(app: &AppHandle, labels: OrbMenuLabels) -> Result<(), String> {
    let state = app.state::<AppState>();
    let snapshot = state.controller.snapshot()?;
    let window = app
        .get_webview_window(ORB_WINDOW)
        .ok_or_else(|| "the floating orb is unavailable".to_string())?;
    let status =
        MenuItem::with_id(app, "orb_status", labels.status, false, None::<&str>).map_err(|error| error.to_string())?;
    let separator_one = PredefinedMenuItem::separator(app).map_err(|error| error.to_string())?;
    let dry_run = CheckMenuItem::with_id(
        app,
        MENU_MODE_DRY_RUN,
        labels.mode_dry_run,
        true,
        snapshot.session_mode == "dry-run",
        None::<&str>,
    )
    .map_err(|error| error.to_string())?;
    let guide = CheckMenuItem::with_id(
        app,
        MENU_MODE_GUIDE,
        labels.mode_guide,
        true,
        snapshot.session_mode == "guide",
        None::<&str>,
    )
    .map_err(|error| error.to_string())?;
    let drive = CheckMenuItem::with_id(
        app,
        MENU_MODE_DRIVE,
        labels.mode_drive,
        true,
        snapshot.session_mode == "drive",
        None::<&str>,
    )
    .map_err(|error| error.to_string())?;
    let background = CheckMenuItem::with_id(
        app,
        MENU_MODE_BACKGROUND,
        labels.mode_background,
        true,
        snapshot.session_mode == "background",
        None::<&str>,
    )
    .map_err(|error| error.to_string())?;
    let separator_two = PredefinedMenuItem::separator(app).map_err(|error| error.to_string())?;
    let live = CheckMenuItem::with_id(app, MENU_LIVE, labels.live, true, live_checked(&snapshot), None::<&str>)
        .map_err(|error| error.to_string())?;
    let separator_three = PredefinedMenuItem::separator(app).map_err(|error| error.to_string())?;
    let stop = MenuItem::with_id(app, MENU_STOP, labels.stop, menu_stop_enabled(&snapshot), None::<&str>)
        .map_err(|error| error.to_string())?;
    let restore =
        MenuItem::with_id(app, MENU_RESTORE, labels.restore, true, None::<&str>).map_err(|error| error.to_string())?;
    let quit = MenuItem::with_id(app, MENU_QUIT, labels.quit, true, None::<&str>).map_err(|error| error.to_string())?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &separator_one,
            &dry_run,
            &guide,
            &drive,
            &background,
            &separator_two,
            &live,
            &separator_three,
            &stop,
            &restore,
            &quit,
        ],
    )
    .map_err(|error| error.to_string())?;
    window
        .popup_menu(&menu)
        .map_err(|error| format!("could not open the orb menu: {error}"))
}

fn handle_menu_event(app: &AppHandle, state: &AppState, event_id: &str) -> Result<(), String> {
    match event_id {
        MENU_MODE_DRY_RUN => select_mode(app, state, "dry-run").map(|_| ()),
        MENU_MODE_GUIDE => select_mode(app, state, "guide").map(|_| ()),
        MENU_MODE_DRIVE => select_mode(app, state, "drive").map(|_| ()),
        MENU_MODE_BACKGROUND => select_mode(app, state, "background").map(|_| ()),
        MENU_LIVE => toggle_live(app, state).map(|_| ()),
        MENU_STOP => stop(app, state).map(|_| ()),
        MENU_RESTORE => restore_main(app, state),
        MENU_QUIT => {
            let _ = state.controller.log("orb_quit", "menu");
            app.exit(0);
            Ok(())
        }
        _ => Ok(()),
    }
}

fn task_reserves_mode(snapshot: &AppSnapshot) -> bool {
    snapshot.pending_confirm.is_some()
        || snapshot.answer_insert == AnswerInsertUi::Inserting
        || snapshot
            .current_task
            .as_ref()
            .is_some_and(|task| matches!(task.state.as_str(), "active" | "queued"))
}

pub fn toggle_voice(app: &AppHandle, state: &AppState) -> Result<AppSnapshot, String> {
    let snapshot = state.controller.snapshot()?;
    if snapshot.pending_confirm.is_some() {
        schedule_restore_main(app, state);
        return Err("handle the pending confirmation in the full window".into());
    }
    if !snapshot.connected || !snapshot.consented {
        schedule_restore_main(app, state);
        return Err("connect and approve access in the full window first".into());
    }
    if live_active(&snapshot) {
        if snapshot.live.phase == crate::live::LivePhase::AwaitingConsent {
            schedule_restore_main(app, state);
            return Err("approve Live microphone access in the full window first".into());
        }
        return Err("Live already owns the audio endpoints".into());
    }
    if snapshot.orb_voice_down || snapshot.hotkey_down || snapshot.voice_input_active {
        state.controller.set_orb_voice(false)?;
        if snapshot.hotkey_down {
            state.controller.set_hotkey(false)?;
        }
    } else {
        state.controller.set_orb_voice(true)?;
    }
    state.controller.snapshot()
}

pub fn select_mode(app: &AppHandle, state: &AppState, requested: &str) -> Result<AppSnapshot, String> {
    if !matches!(requested, "dry-run" | "guide" | "drive" | "background") {
        return Err("unknown work mode".into());
    }
    let snapshot = state.controller.snapshot()?;
    if !snapshot.connected || !snapshot.consented {
        schedule_restore_main(app, state);
        return Err("connect and approve access in the full window first".into());
    }
    if task_reserves_mode(&snapshot) {
        schedule_restore_main(app, state);
        return Err("finish or stop the current task and confirmation before switching modes".into());
    }
    if snapshot.live.phase == crate::live::LivePhase::AwaitingConsent {
        schedule_restore_main(app, state);
        return Err("approve Live microphone access in the full window first".into());
    }
    let planner = state.model_settings.selected().map(|choice| choice.provider);
    let effective = crate::effective_planner_mode(planner, requested);
    if effective != requested {
        schedule_restore_main(app, state);
        return Err("the selected planner does not support that work mode".into());
    }
    if snapshot.session_mode == effective
        && state
            .last_connection
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .is_none_or(|connection| connection.mode == effective)
    {
        return Ok(snapshot);
    }
    if effective == "drive" && !snapshot.drive_consented {
        schedule_restore_main(app, state);
        return Err("approve Drive control separately in the full window first".into());
    }
    let mut connection = state
        .last_connection
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
        .unwrap_or_else(|| ConnectionSettings {
            url: crate::requested_brain_url(state),
            mode: snapshot.session_mode.clone(),
            private: None,
        });
    if effective == "background" && connection.private.is_none() {
        schedule_restore_main(app, state);
        return Err("set a target application in the full window for Background mode".into());
    }
    connection.mode = effective.into();
    match crate::connect_session_request(state, connection.url, connection.mode, connection.private) {
        Ok(snapshot) => {
            let _ = state.controller.log("orb_mode_selected", format!("mode={requested}"));
            Ok(snapshot)
        }
        Err(error) => {
            schedule_restore_main(app, state);
            Err(error)
        }
    }
}

pub fn toggle_live(app: &AppHandle, state: &AppState) -> Result<AppSnapshot, String> {
    let snapshot = state.controller.snapshot()?;
    if live_checked(&snapshot) {
        if snapshot.live.phase == crate::live::LivePhase::Stopping {
            return Ok(snapshot);
        }
        let before = snapshot;
        let after = state.controller.live_stop()?;
        if crate::live_stop_reaches_session(&before) {
            let _ = state.session.live_stop(after.live.generation);
        }
        let _ = state.controller.log("orb_live_disabled", "menu");
        return Ok(after);
    }
    if !snapshot.connected || !snapshot.consented {
        schedule_restore_main(app, state);
        return Err("connect and approve access in the full window first".into());
    }
    match crate::start_live_request(state) {
        Ok(snapshot) => {
            let _ = state.controller.log("orb_live_enabled", "menu");
            if snapshot.live.phase == crate::live::LivePhase::AwaitingConsent {
                schedule_restore_main(app, state);
            }
            Ok(snapshot)
        }
        Err(error) => {
            schedule_restore_main(app, state);
            Err(error)
        }
    }
}

pub fn stop(app: &AppHandle, state: &AppState) -> Result<AppSnapshot, String> {
    let _ = app;
    let snapshot = state.controller.snapshot()?;
    if snapshot.orb_voice_down {
        let _ = state.controller.set_orb_voice(false);
    }
    if snapshot.hotkey_down {
        let _ = state.controller.set_hotkey(false);
    }
    let next = crate::stop_active_work(&state.controller, &state.session)?;
    let _ = state.controller.log("orb_stop", "menu");
    Ok(next)
}

pub fn quit(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _ = state.controller.log("orb_quit", "command");
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temporary_path() -> PathBuf {
        std::env::temp_dir()
            .join(format!(
                "freefall-compact-orb-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ))
            .join(POSITION_FILE)
    }

    #[test]
    fn position_clamps_inside_negative_and_secondary_monitors() {
        let monitors = [
            WorkArea {
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
            WorkArea {
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
            },
        ];
        let left = clamp_position(OrbPosition { x: -2500, y: 2000 }, 88, 88, &monitors, 12);
        assert_eq!(left, OrbPosition { x: -1908, y: 980 });
        let right = clamp_position(OrbPosition { x: 4000, y: -100 }, 88, 88, &monitors, 12);
        assert_eq!(right, OrbPosition { x: 2460, y: 12 });
    }

    #[test]
    fn remembered_position_moves_to_nearest_remaining_monitor() {
        let monitors = [WorkArea {
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
        }];
        let moved = clamp_position(OrbPosition { x: -1500, y: 420 }, 88, 88, &monitors, 12);
        assert_eq!(moved, OrbPosition { x: 12, y: 420 });
        let tiny = WorkArea {
            x: 500,
            y: 300,
            width: 60,
            height: 48,
        };
        let centered = clamp_position(OrbPosition { x: 0, y: 0 }, 88, 88, &[tiny], 12);
        assert_eq!(centered, OrbPosition { x: 486, y: 280 });
    }

    #[test]
    fn default_position_sits_inside_primary_work_area() {
        let area = WorkArea {
            x: 0,
            y: 40,
            width: 1920,
            height: 1040,
        };
        assert_eq!(
            default_position(88, 88, area, DEFAULT_MARGIN),
            OrbPosition { x: 1808, y: 968 }
        );
    }

    #[test]
    fn position_store_recovers_from_missing_corrupt_and_future_files() {
        let path = temporary_path();
        let store = PositionStore::new(&path);
        assert_eq!(store.load(), None);

        let position = OrbPosition { x: -1200, y: 340 };
        store.save_now(position);
        assert_eq!(store.load(), Some(position));

        fs::write(&path, b"not-json").unwrap();
        assert_eq!(store.load(), None);

        fs::write(&path, br#"{"version":99,"x":1,"y":2}"#).unwrap();
        assert_eq!(store.load(), None);

        fs::write(&path, vec![b'x'; (MAX_POSITION_BYTES + 1) as usize]).unwrap();
        assert_eq!(store.load(), None);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn missing_monitor_list_never_returns_unbounded_coordinates() {
        assert_eq!(
            clamp_position(OrbPosition { x: -9000, y: 9000 }, 88, 88, &[], EDGE_MARGIN),
            OrbPosition { x: 12, y: 12 }
        );
    }

    #[test]
    fn menu_stop_stays_disabled_for_idle_state_and_enables_for_active_work() {
        let mut snapshot = crate::initial_snapshot(None, crate::runtime::FeatureFlags::default());
        assert!(!menu_stop_enabled(&snapshot));
        snapshot.voice_input_active = true;
        assert!(menu_stop_enabled(&snapshot));
        snapshot.voice_input_active = false;
        snapshot.current_task = Some(crate::runtime::CurrentTaskUi {
            id: "task-1".into(),
            state: "active".into(),
            title: "Task".into(),
            notes: Vec::new(),
            started_at_ms: None,
            ended_at_ms: None,
        });
        assert!(menu_stop_enabled(&snapshot));
    }
}
