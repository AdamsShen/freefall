use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use freefall_client_core::host::{Host, HostEvent, HostOptions};
use freefall_client_core::protocol::Mode;
use freefall_client_core::transport::WsTransport;
use freefall_protocol::{InkDraw, InkShape};
use freefall_windows::win;
use freefall_windows::win::monitor::Monitor;
use serde::Serialize;

use crate::content_settings::ContentSettingsStore;
use crate::memory_store::MemoryStore;
use crate::rich_overlay::SavedOverlay;
use crate::runtime::{AnswerInsertUi, ConfirmPrompt, ControllerClient};
use crate::safety_settings::SafetySettingsStore;

enum SessionCommand {
    Connect {
        url: String,
        mode: String,
        private: Option<String>,
        owner_token: Option<String>,
        resume_live: Option<String>,
        reply: Option<SyncSender<Result<(), String>>>,
    },
    Submit {
        text: String,
    },
    SubmitReplay {
        text: String,
        reply: SyncSender<Result<(), String>>,
    },
    LiveStart {
        provider: Option<String>,
        generation: u64,
    },
    LiveStop {
        generation: u64,
    },
    InsertAnswer {
        text: String,
    },
    Confirm {
        id: String,
        approved: bool,
    },
    DrawEvent {
        kind: String,
        ids: Vec<String>,
    },
    SetMemory {
        text: String,
    },
    SetConfirmCountdown {
        seconds: u8,
    },
    SetPointerTolerance {
        value: freefall_client_core::safety::PointerTolerance,
    },
    LessonPrevious,
    LessonNext,
    Stop,
    RevokeDrive {
        reply: SyncSender<()>,
    },
    Disconnect,
    Shutdown,
}

#[derive(Clone)]
pub struct SessionClient {
    commands: SyncSender<SessionCommand>,
}

impl SessionClient {
    pub fn connect(
        &self,
        url: impl Into<String>,
        mode: impl Into<String>,
        private: Option<String>,
    ) -> Result<(), String> {
        self.send(SessionCommand::Connect {
            url: url.into(),
            mode: mode.into(),
            private,
            owner_token: None,
            resume_live: None,
            reply: None,
        })
    }

    pub fn connect_with_owner(
        &self,
        url: impl Into<String>,
        mode: impl Into<String>,
        private: Option<String>,
        owner_token: Option<String>,
    ) -> Result<(), String> {
        self.send(SessionCommand::Connect {
            url: url.into(),
            mode: mode.into(),
            private,
            owner_token,
            resume_live: None,
            reply: None,
        })
    }

    pub fn reconnect_with_owner(
        &self,
        url: impl Into<String>,
        mode: impl Into<String>,
        private: Option<String>,
        owner_token: Option<String>,
        resume_live: Option<String>,
    ) -> Result<(), String> {
        let (reply, receiver) = mpsc::sync_channel(1);
        self.send(SessionCommand::Connect {
            url: url.into(),
            mode: mode.into(),
            private,
            owner_token,
            resume_live,
            reply: Some(reply),
        })?;
        receiver
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "session reconnect did not answer in time".to_string())?
    }

    pub fn submit(&self, text: impl Into<String>) -> Result<(), String> {
        self.send(SessionCommand::Submit { text: text.into() })
    }

    pub fn submit_replay(&self, text: impl Into<String>) -> Result<(), String> {
        let (reply, receiver) = mpsc::sync_channel(1);
        self.send(SessionCommand::SubmitReplay {
            text: text.into(),
            reply,
        })?;
        receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "session did not answer the replay request".to_string())?
    }

    pub fn live_start(&self, provider: Option<String>, generation: u64) -> Result<(), String> {
        self.send(SessionCommand::LiveStart { provider, generation })
    }

    pub fn live_stop(&self, generation: u64) -> Result<(), String> {
        self.send(SessionCommand::LiveStop { generation })
    }

    pub fn insert_answer(&self, text: impl Into<String>) -> Result<(), String> {
        self.send(SessionCommand::InsertAnswer { text: text.into() })
    }

    pub fn confirm(&self, id: impl Into<String>, approved: bool) -> Result<(), String> {
        self.send(SessionCommand::Confirm {
            id: id.into(),
            approved,
        })
    }

    pub fn draw_event(&self, kind: impl Into<String>, ids: Vec<String>) -> Result<(), String> {
        self.send(SessionCommand::DrawEvent { kind: kind.into(), ids })
    }

    pub fn set_memory(&self, text: impl Into<String>) -> Result<(), String> {
        self.send(SessionCommand::SetMemory { text: text.into() })
    }

    pub fn set_confirm_countdown(&self, seconds: u8) -> Result<(), String> {
        self.send(SessionCommand::SetConfirmCountdown { seconds })
    }

    pub fn set_pointer_tolerance(&self, value: &str) -> Result<(), String> {
        self.send(SessionCommand::SetPointerTolerance {
            value: freefall_client_core::safety::PointerTolerance::parse(value),
        })
    }

    pub fn lesson_previous(&self) -> Result<(), String> {
        self.send(SessionCommand::LessonPrevious)
    }

    pub fn lesson_next(&self) -> Result<(), String> {
        self.send(SessionCommand::LessonNext)
    }

    pub fn stop(&self) -> Result<(), String> {
        self.send(SessionCommand::Stop)
    }

    pub fn revoke_drive(&self) -> Result<(), String> {
        let (reply, receiver) = mpsc::sync_channel(1);
        self.commands
            .send(SessionCommand::RevokeDrive { reply })
            .map_err(|_| "session queue is unavailable".to_string())?;
        receiver
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "session did not answer the Drive revocation in time".to_string())?;
        Ok(())
    }

    pub fn disconnect(&self) -> Result<(), String> {
        self.send(SessionCommand::Disconnect)
    }

    pub fn shutdown(&self) -> Result<(), String> {
        self.send(SessionCommand::Shutdown)
    }

    fn send(&self, command: SessionCommand) -> Result<(), String> {
        self.commands
            .try_send(command)
            .map_err(|_| "session queue is full or unavailable".to_string())
    }
}

pub struct SessionWorker {
    client: SessionClient,
}

impl SessionWorker {
    pub fn start(
        controller: ControllerClient,
        memory: Arc<MemoryStore>,
        content_settings: Arc<ContentSettingsStore>,
        safety_settings: Arc<SafetySettingsStore>,
    ) -> Result<Self, String> {
        let (commands, receiver) = mpsc::sync_channel(64);
        thread::Builder::new()
            .name("freefall-session".into())
            .spawn(move || run(receiver, controller, memory, content_settings, safety_settings))
            .map_err(|error| error.to_string())?;
        Ok(Self {
            client: SessionClient { commands },
        })
    }

    pub fn client(&self) -> SessionClient {
        self.client.clone()
    }
}

struct Worker {
    controller: ControllerClient,
    host: Option<Host<WsTransport>>,
    live_audio_enabled: bool,
    push_to_talk: bool,
    voice_retry_after: Instant,
    voice_failure_reported: bool,
    overlay_enabled: bool,
    private_mode: bool,
    drawing_capture: Option<bool>,
    mode: Mode,
    last_password_check: Instant,
    password_mask_failed: bool,
    lesson: Lesson,
    memory: Arc<MemoryStore>,
    content_settings: Arc<ContentSettingsStore>,
    safety_settings: Arc<SafetySettingsStore>,
    remembered_task_ids: HashSet<String>,
    insert: PendingInsert,
    presented_confirm: Option<String>,
}

#[derive(Default)]
struct PendingInsert {
    active: bool,
    command_id: Option<String>,
    planned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsertOutcome {
    Planned,
    Inserted,
    Failed,
}

impl PendingInsert {
    fn is_pending(&self) -> bool {
        self.active
    }

    fn begin(&mut self) {
        self.active = true;
        self.command_id = None;
        self.planned = false;
    }

    fn cancel(&mut self) {
        self.active = false;
        self.command_id = None;
        self.planned = false;
    }

    fn observe(&mut self, event: &HostEvent) -> Option<InsertOutcome> {
        if !self.is_pending() {
            return None;
        }
        match event {
            HostEvent::Commands(commands) if self.command_id.is_none() => {
                if let Some(command) = commands
                    .cmds
                    .iter()
                    .find(|command| command.line.trim_start().starts_with("type "))
                {
                    self.command_id = Some(command.cmd_id.clone());
                    self.planned = command.mode == Some(Mode::DryRun);
                }
                None
            }
            HostEvent::CommandResult(result) if self.command_id.as_deref() == Some(result.cmd_id.as_str()) => {
                let outcome = if !result.ok {
                    InsertOutcome::Failed
                } else if self.planned {
                    InsertOutcome::Planned
                } else {
                    InsertOutcome::Inserted
                };
                self.cancel();
                Some(outcome)
            }
            HostEvent::Error { code, .. } if code == "insert" => {
                self.cancel();
                Some(InsertOutcome::Failed)
            }
            HostEvent::Stopped => {
                self.cancel();
                Some(InsertOutcome::Failed)
            }
            _ => None,
        }
    }
}

impl From<InsertOutcome> for AnswerInsertUi {
    fn from(outcome: InsertOutcome) -> Self {
        match outcome {
            InsertOutcome::Planned => Self::Planned,
            InsertOutcome::Inserted => Self::Inserted,
            InsertOutcome::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeachingUi {
    pub active: bool,
    pub step: Option<u32>,
    pub position: usize,
    pub total: usize,
}

struct LessonStep {
    number: u32,
    scene: Option<SavedOverlay>,
}

#[derive(Default)]
struct Lesson {
    steps: Vec<LessonStep>,
    current: Option<usize>,
}

enum LessonChange {
    Same,
    Restore(Option<SavedOverlay>),
    New,
}

impl Lesson {
    fn ui(&self) -> TeachingUi {
        let Some(index) = self.current else {
            return TeachingUi::default();
        };
        TeachingUi {
            active: true,
            step: self.steps.get(index).map(|step| step.number),
            position: index.saturating_add(1),
            total: self.steps.len(),
        }
    }

    fn capture(&mut self, scene: Option<SavedOverlay>) {
        if let Some(index) = self.current
            && let Some(step) = self.steps.get_mut(index)
        {
            step.scene = scene;
        }
    }

    fn begin(&mut self, number: u32) -> LessonChange {
        if self
            .current
            .and_then(|index| self.steps.get(index))
            .is_some_and(|step| step.number == number)
        {
            return LessonChange::Same;
        }
        if number == 1
            && self
                .current
                .is_some_and(|index| self.steps.get(index).is_some_and(|step| step.number != 1))
        {
            self.steps.clear();
            self.current = None;
        }
        if let Some(index) = self.steps.iter().position(|step| step.number == number) {
            self.current = Some(index);
            return LessonChange::Restore(self.steps[index].scene.clone());
        }
        self.steps.push(LessonStep { number, scene: None });
        self.steps.sort_by_key(|step| step.number);
        self.current = self.steps.iter().position(|step| step.number == number);
        LessonChange::New
    }

    fn move_by(&mut self, delta: isize, current_scene: Option<SavedOverlay>) -> Option<Option<SavedOverlay>> {
        let current = self.current?;
        let target = current.checked_add_signed(delta)?;
        let scene = self.steps.get(target)?.scene.clone();
        self.capture(current_scene);
        self.current = Some(target);
        Some(scene)
    }

    fn clear(&mut self) {
        self.steps.clear();
        self.current = None;
    }
}

fn run(
    commands: Receiver<SessionCommand>,
    controller: ControllerClient,
    memory: Arc<MemoryStore>,
    content_settings: Arc<ContentSettingsStore>,
    safety_settings: Arc<SafetySettingsStore>,
) {
    let mut worker = Worker {
        controller,
        host: None,
        live_audio_enabled: false,
        push_to_talk: false,
        voice_retry_after: Instant::now(),
        voice_failure_reported: false,
        overlay_enabled: false,
        private_mode: false,
        drawing_capture: Some(false),
        mode: Mode::DryRun,
        last_password_check: Instant::now(),
        password_mask_failed: false,
        lesson: Lesson::default(),
        memory,
        content_settings,
        safety_settings,
        remembered_task_ids: HashSet::new(),
        insert: PendingInsert::default(),
        presented_confirm: None,
    };
    loop {
        match commands.recv_timeout(Duration::from_millis(8)) {
            Ok(SessionCommand::Connect {
                url,
                mode,
                private,
                owner_token,
                resume_live,
                reply,
            }) => {
                let reconnect_with_live = resume_live.is_some();
                worker.disconnect_for_reconnect(reconnect_with_live);
                let result = worker.connect(&url, &mode, private, owner_token);
                if result.is_ok()
                    && let Some(provider) = resume_live
                    && let Err(error) = worker.resume_live(Some(provider))
                {
                    let _ = worker.controller.live_disconnected(error.clone());
                }
                if let Err(error) = &result {
                    let _ = worker.controller.session_status(false, Some(error.clone()));
                }
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            Ok(SessionCommand::Submit { text }) => {
                if let Err(error) = worker.submit(&text) {
                    let connected = worker.host.is_some();
                    let _ = worker.controller.session_status(connected, Some(error));
                }
            }
            Ok(SessionCommand::SubmitReplay { text, reply }) => {
                let events = if worker.mode != Mode::DryRun {
                    Err("history replay requires a Dry-run session".to_string())
                } else if let Some(host) = worker.host.as_mut() {
                    host.submit_replay(&text)
                } else {
                    Err("not connected".to_string())
                };
                let result = match events {
                    Ok(events) => {
                        worker.forward(events);
                        Ok(())
                    }
                    Err(error) => Err(error),
                };
                let _ = reply.send(result);
            }
            Ok(SessionCommand::LiveStart { provider, generation }) => {
                worker.release_push_to_talk(true);
                if let Some(host) = worker.host.as_mut()
                    && let Err(error) = host.live_start_at(true, provider.as_deref(), generation)
                {
                    let _ = worker.controller.live_disconnected(error);
                }
            }
            Ok(SessionCommand::LiveStop { generation }) => {
                worker.live_audio_enabled = false;
                if let Some(host) = worker.host.as_mut() {
                    let _ = host.live_stop_at(generation);
                }
            }
            Ok(SessionCommand::InsertAnswer { text }) => {
                if worker.begin_insert(&text).is_err() {
                    worker.insert.cancel();
                    let _ = worker.controller.answer_insert_state(AnswerInsertUi::Failed);
                }
            }
            Ok(SessionCommand::Confirm { id, approved }) => {
                if let Some(host) = worker.host.as_mut() {
                    let error = host.reply_confirm(&id, approved).err();
                    let _ = worker.controller.history_confirmation(&id);
                    let _ = worker.controller.set_confirm(None);
                    worker.presented_confirm = None;
                    if let Some(error) = error {
                        let _ = worker.controller.session_status(true, Some(error));
                    }
                }
            }
            Ok(SessionCommand::DrawEvent { kind, ids }) => {
                if let Some(host) = worker.host.as_mut() {
                    if let Err(error) = host.draw_event(&kind, &ids, "user") {
                        let _ = worker.controller.log("draw_event_failed", error);
                    }
                    host.invalidate_capture();
                }
            }
            Ok(SessionCommand::SetMemory { text }) => {
                if let Some(host) = worker.host.as_mut()
                    && let Err(error) = host.set_memory(&text)
                {
                    let _ = worker.controller.log("memory_sync_failed", error);
                }
            }
            Ok(SessionCommand::SetConfirmCountdown { seconds }) => {
                if let Some(host) = worker.host.as_mut() {
                    host.set_confirm_countdown(f64::from(seconds));
                }
            }
            Ok(SessionCommand::SetPointerTolerance { value }) => {
                if let Some(host) = worker.host.as_mut() {
                    host.set_pointer_tolerance(value);
                }
            }
            Ok(SessionCommand::LessonPrevious) => worker.move_lesson(-1),
            Ok(SessionCommand::LessonNext) => worker.move_lesson(1),
            Ok(SessionCommand::Stop) => {
                if worker.insert.is_pending() {
                    worker.insert.cancel();
                    let _ = worker.controller.answer_insert_state(AnswerInsertUi::Failed);
                }
                worker.release_push_to_talk(false);
                worker.live_audio_enabled = false;
                if let Some(host) = worker.host.as_mut() {
                    match host.stop() {
                        Ok(events) => worker.forward(events),
                        Err(error) => {
                            let _ = worker.controller.session_status(true, Some(error));
                        }
                    }
                }
                let _ = worker.controller.live_stop();
                let _ = worker.controller.live_finish_stop();
            }
            Ok(SessionCommand::RevokeDrive { reply }) => {
                worker.revoke_drive();
                let _ = reply.send(());
            }
            Ok(SessionCommand::Disconnect) => worker.disconnect(),
            Ok(SessionCommand::Shutdown) => {
                worker.disconnect();
                break;
            }
            Err(RecvTimeoutError::Disconnected) => {
                worker.disconnect();
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        worker.tick();
    }
}

impl Worker {
    fn reconcile_presented_confirm(&mut self) {
        if self.presented_confirm.is_some() && self.host.as_ref().and_then(|host| host.pending_confirm_id()).is_none() {
            self.presented_confirm = None;
            let _ = self.controller.set_confirm(None);
        }
    }

    fn begin_insert(&mut self, text: &str) -> Result<(), String> {
        if self.insert.is_pending() {
            return Err("an insert is already in progress".into());
        }
        let host = self.host.as_mut().ok_or("not connected")?;
        if !host.insert_answer(text)? {
            return Err("there is nothing to insert".into());
        }
        self.insert.begin();
        let _ = self.controller.answer_insert_state(AnswerInsertUi::Inserting);
        Ok(())
    }

    fn publish_lesson_ui(&self) {
        let _ = self.controller.teaching_ui(self.lesson.ui());
    }

    fn apply_lesson_step(&mut self, draw: &InkDraw) -> bool {
        if draw.shape != InkShape::Step {
            return false;
        }
        let Some(number) = draw
            .params
            .get("number")
            .and_then(|value| value.as_u64())
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| (1..=999).contains(value))
        else {
            return false;
        };
        let previous_scene = crate::overlay_native::saved_snapshot().ok();
        self.lesson.capture(previous_scene);
        let change = self.lesson.begin(number);
        self.publish_lesson_ui();
        match change {
            LessonChange::Same => false,
            LessonChange::New => {
                let _ = crate::overlay_native::clear();
                false
            }
            LessonChange::Restore(scene) => {
                let _ = crate::overlay_native::clear();
                if let Some(scene) = scene {
                    match crate::overlay_native::restore_saved(&scene) {
                        Ok(restored) => {
                            let _ = self
                                .controller
                                .log("lesson_step_restored", format!("step={number}; items={restored}"));
                            true
                        }
                        Err(error) => {
                            let _ = self.controller.log("lesson_step_restore_failed", error);
                            false
                        }
                    }
                } else {
                    false
                }
            }
        }
    }

    fn move_lesson(&mut self, delta: isize) {
        let current_scene = crate::overlay_native::saved_snapshot().ok();
        let Some(target_scene) = self.lesson.move_by(delta, current_scene) else {
            return;
        };
        self.publish_lesson_ui();
        let _ = crate::overlay_native::clear();
        if let Some(scene) = target_scene {
            match crate::overlay_native::restore_saved(&scene) {
                Ok(restored) => {
                    let ui = self.lesson.ui();
                    let _ = self.controller.log(
                        "lesson_step_moved",
                        format!(
                            "step={}; position={}; total={}; items={restored}",
                            ui.step.unwrap_or_default(),
                            ui.position,
                            ui.total
                        ),
                    );
                }
                Err(error) => {
                    let _ = self.controller.log("lesson_step_restore_failed", error);
                }
            }
        }
        if let Some(host) = self.host.as_mut() {
            let _ = host.draw_event("lesson_step", &[], "user");
            host.invalidate_capture();
        }
    }

    fn connect(
        &mut self,
        url: &str,
        mode: &str,
        private: Option<String>,
        owner_token: Option<String>,
    ) -> Result<(), String> {
        let mode = match mode {
            "dry-run" | "" => Mode::DryRun,
            "drive" => Mode::Drive,
            "guide" => Mode::Guide,
            "background" => Mode::Background,
            other => return Err(format!("unknown mode: {other}")),
        };
        let snapshot = self.controller.snapshot()?;
        if !snapshot.consented {
            return Err("screen and microphone consent is required before connecting".into());
        }
        if mode == Mode::Drive && !snapshot.drive_consented {
            return Err("Drive mode requires explicit consent".into());
        }
        win::init()?;
        let target = private.as_deref().map(win::find_target).transpose()?;
        let backends = match &target {
            Some(target) => win::backends(Some(target.clone()), mode == Mode::Background)?,
            None => win::backends(None, false)?,
        };
        let display = win::probe::display_under_pointer(&backends.capture.displays());
        let mut options = HostOptions::new(freefall_windows::CLIENT_NAME, url);
        options.mode = mode;
        options.pointer_tolerance = freefall_client_core::safety::PointerTolerance::parse(
            crate::pointer_tolerance::PointerToleranceStore::load(
                crate::pointer_tolerance::PointerToleranceStore::default_path(),
            ).current().as_str(),
        );
        options.owner_token = owner_token;
        options.private = private;
        options.target = target;
        options.ask_confirm = true;
        options.hide_password_managers = true;
        options.display = Some(display);
        options.allow_drive = mode == Mode::Drive && snapshot.drive_consented;
        options.draw = snapshot.features.rich_overlay;
        options.live = snapshot.features.live_duplex;
        options.app_notes = self.content_settings.current().app_notes_enabled;
        let safety = self.safety_settings.current();
        options.confirmations = safety.confirm_risky;
        options.confirm_countdown = f64::from(safety.countdown_s);
        let overlay_enabled = snapshot.features.rich_overlay;
        let private_mode = options.private.is_some();
        self.insert.cancel();
        let _ = self.controller.answer_insert_state(AnswerInsertUi::Idle);
        self.last_password_check = Instant::now();
        crate::overlay_native::clear_password_mask();
        let monitor = Monitor::start()?;
        let (mut host, initial) = Host::connect(options, backends, Box::new(move || monitor.drain()))?;
        self.overlay_enabled = overlay_enabled;
        self.private_mode = private_mode;
        self.mode = mode;
        self.remembered_task_ids.clear();
        self.sync_memory(&mut host);
        self.host = Some(host);
        let _ = self.controller.session_status_with_mode(true, mode.as_str(), None);
        self.forward(initial);
        Ok(())
    }

    fn resume_live(&mut self, provider: Option<String>) -> Result<(), String> {
        let snapshot = self.controller.snapshot()?;
        if !snapshot.live_consented {
            return Ok(());
        }
        let snapshot = self.controller.live_start()?;
        let host = self.host.as_mut().ok_or("not connected")?;
        host.live_start_at(true, provider.as_deref(), snapshot.live.generation)
    }

    fn disconnect(&mut self) {
        self.disconnect_inner(false);
    }

    fn drive_active(&self) -> bool {
        self.mode == Mode::Drive || self.host.as_ref().is_some_and(|host| host.mode() == Mode::Drive)
    }

    fn revoke_drive(&mut self) {
        if !self.drive_active() {
            return;
        }
        if self.insert.is_pending() {
            self.insert.cancel();
            let _ = self.controller.answer_insert_state(AnswerInsertUi::Failed);
        }
        self.release_push_to_talk(false);
        self.live_audio_enabled = false;
        if let Some(host) = self.host.as_mut() {
            match host.stop() {
                Ok(events) => self.forward(events),
                Err(error) => {
                    let _ = self.controller.log("drive_revoke_stop_failed", error);
                }
            }
        }
        self.disconnect_inner(false);
    }

    fn disconnect_for_reconnect(&mut self, preserve_live: bool) {
        let awaiting_consent = self
            .controller
            .snapshot()
            .map(|snapshot| snapshot.live.phase == crate::live::LivePhase::AwaitingConsent)
            .unwrap_or(false);
        self.disconnect_inner(preserve_live || awaiting_consent);
    }

    fn disconnect_inner(&mut self, preserve_live: bool) {
        if self.insert.is_pending() {
            self.insert.cancel();
            let _ = self.controller.answer_insert_state(AnswerInsertUi::Failed);
        }
        self.release_push_to_talk(false);
        let live_active = !preserve_live && self.live_is_active();
        if self.host.take().is_some() {
            if live_active {
                let _ = self.controller.live_disconnected("session disconnected");
            }
        }
        self.live_audio_enabled = false;
        self.overlay_enabled = false;
        self.private_mode = false;
        self.mode = Mode::DryRun;
        let _ = crate::overlay_native::clear();
        crate::overlay_native::clear_password_mask();
        let _ = crate::overlay_native::set_capture_policy(false, false);
        self.drawing_capture = Some(false);
        self.password_mask_failed = false;
        self.last_password_check = Instant::now();
        self.lesson.clear();
        self.remembered_task_ids.clear();
        self.presented_confirm = None;
        self.publish_lesson_ui();
        let _ = self
            .controller
            .session_status_with_mode(false, Mode::DryRun.as_str(), None);
        let _ = self.controller.set_confirm(None);
    }

    fn live_is_active(&self) -> bool {
        self.controller
            .snapshot()
            .map(|snapshot| {
                !matches!(
                    snapshot.live.phase,
                    crate::live::LivePhase::Off | crate::live::LivePhase::Failed | crate::live::LivePhase::Stopping
                )
            })
            .unwrap_or(false)
    }

    fn submit(&mut self, text: &str) -> Result<(), String> {
        let snapshot = self.controller.snapshot()?;
        if !snapshot.consented || !snapshot.screen_shared {
            return Err("screen sharing was not approved".into());
        }
        if self.drive_active() && !snapshot.drive_consented {
            self.revoke_drive();
            return Err("Drive consent was revoked; the Drive session was disconnected".into());
        }
        let events = self.host.as_mut().ok_or("not connected")?.submit(text)?;
        self.forward(events);
        let _ = self.controller.session_status(true, None);
        Ok(())
    }

    fn tick(&mut self) {
        let mut hotkey_down = false;
        let mut orb_voice_down = false;
        let mut voice_available = false;
        let mut drive_consent_revoked = false;
        self.refresh_password_mask();
        if let Ok(snapshot) = self.controller.snapshot() {
            hotkey_down = snapshot.hotkey_down;
            orb_voice_down = snapshot.orb_voice_down;
            drive_consent_revoked = self.drive_active() && !snapshot.drive_consented;
            voice_available = snapshot.features.live_duplex
                && snapshot.consented
                && snapshot.connected
                && snapshot.permissions.microphone
                && matches!(
                    snapshot.live.phase,
                    crate::live::LivePhase::Off | crate::live::LivePhase::Failed
                );
            let capture = snapshot.model_sees_drawings && !self.private_mode;
            if self.overlay_enabled && self.drawing_capture != Some(capture) {
                if let Err(error) = crate::overlay_native::set_capture_policy(capture, self.private_mode) {
                    let _ = self.controller.log("overlay_capture_error", error);
                }
                self.drawing_capture = Some(capture);
            }
        }
        if drive_consent_revoked {
            self.revoke_drive();
            return;
        }
        let Some(host) = self.host.as_mut() else {
            return;
        };
        match host.poll(Duration::from_millis(5)) {
            Ok(events) => self.forward(events),
            Err(error) => {
                self.host = None;
                if self.insert.is_pending() {
                    self.insert.cancel();
                    let _ = self.controller.answer_insert_state(AnswerInsertUi::Failed);
                }
                self.live_audio_enabled = false;
                self.release_push_to_talk(false);
                if self.live_is_active() {
                    let _ = self.controller.live_disconnected(error.clone());
                }
                let _ = self.controller.session_status(false, Some(error));
                return;
            }
        }
        self.reconcile_presented_confirm();
        self.sync_push_to_talk(push_to_talk_down(hotkey_down, orb_voice_down) && voice_available);
        if self.overlay_enabled {
            while let Some(action) = crate::overlay_native::take_action() {
                if let Some(host) = self.host.as_mut() {
                    let _ = host.draw_event(&action.kind, &action.ids, "user");
                    host.invalidate_capture();
                }
            }
        }
        if !self.live_audio_enabled {
            return;
        }
        for _ in 0..16 {
            let Ok(Some(pcm)) = self.controller.live_input() else {
                break;
            };
            if let Some(host) = self.host.as_mut()
                && let Err(error) = host.send_audio(&pcm)
            {
                let _ = self.controller.live_disconnected(error);
                self.live_audio_enabled = false;
                break;
            }
        }
        let diagnostics = self.controller.live_audio_diagnostics().unwrap_or_default();
        for diagnostic in diagnostics {
            let _ = self.controller.audio_diagnostic(diagnostic.kind, diagnostic.detail);
        }
    }

    fn sync_push_to_talk(&mut self, down: bool) {
        if !down {
            self.voice_failure_reported = false;
            self.release_push_to_talk(true);
            return;
        }
        if !self.push_to_talk {
            if Instant::now() < self.voice_retry_after {
                return;
            }
            match self.controller.voice_start() {
                Ok(()) => {
                    let captured = self
                        .host
                        .as_mut()
                        .ok_or_else(|| "not connected".to_string())
                        .and_then(|host| host.capture_once());
                    match captured {
                        Ok(events) => {
                            self.push_to_talk = true;
                            self.voice_failure_reported = false;
                            self.forward(events);
                        }
                        Err(error) => {
                            let _ = self.controller.voice_stop();
                            let _ = self.controller.log("voice_capture_failed", error);
                            self.voice_retry_after = Instant::now() + Duration::from_secs(1);
                            return;
                        }
                    }
                }
                Err(error) => {
                    self.voice_retry_after = Instant::now() + Duration::from_secs(1);
                    if !self.voice_failure_reported {
                        let _ = self.controller.log("voice_start_failed", error);
                        self.voice_failure_reported = true;
                    }
                    return;
                }
            }
        }
        if let Err(error) = self.send_push_to_talk_audio() {
            let _ = self.controller.log("voice_audio_failed", error);
            self.release_push_to_talk(false);
        }
    }

    fn send_push_to_talk_audio(&mut self) -> Result<(), String> {
        for _ in 0..16 {
            let Some(pcm) = self.controller.live_input()? else {
                break;
            };
            if pcm.is_empty() {
                continue;
            }
            self.host
                .as_mut()
                .ok_or_else(|| "not connected".to_string())?
                .send_audio(&pcm)?;
        }
        Ok(())
    }

    fn release_push_to_talk(&mut self, end_utterance: bool) {
        if !self.push_to_talk {
            return;
        }
        self.push_to_talk = false;
        if end_utterance && let Some(host) = self.host.as_mut() {
            for _ in 0..64 {
                match self.controller.live_input() {
                    Ok(Some(pcm)) if !pcm.is_empty() => {
                        if let Err(error) = host.send_audio(&pcm) {
                            let _ = self.controller.log("voice_audio_failed", error);
                            break;
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(error) => {
                        let _ = self.controller.log("voice_input_failed", error);
                        break;
                    }
                }
            }
            match pointer_position() {
                Ok((x, y)) => {
                    if let Err(error) = host.end_audio(x, y) {
                        let _ = self.controller.log("voice_end_failed", error);
                    }
                }
                Err(error) => {
                    let _ = self.controller.log("voice_pointer_failed", error);
                }
            }
        }
        let _ = self.controller.voice_stop();
    }

    fn refresh_password_mask(&mut self) {
        if !self.overlay_enabled || (!self.password_mask_failed && !crate::overlay_native::has_content()) {
            return;
        }
        if self.last_password_check.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_password_check = Instant::now();
        match win::probe::password_field_rects() {
            Ok(areas) => {
                let _ = crate::overlay_native::set_password_mask(&areas);
                if self.password_mask_failed {
                    let _ = self
                        .controller
                        .log("overlay_password_mask_recovered", "field check succeeded");
                }
                self.password_mask_failed = false;
            }
            Err(error) => {
                crate::overlay_native::block_for_password_mask_failure();
                if !self.password_mask_failed {
                    let _ = self.controller.log("overlay_password_mask_failed", error);
                }
                self.password_mask_failed = true;
            }
        }
    }

    fn forward(&mut self, events: Vec<HostEvent>) {
        let mut overlay_changed = false;
        for event in events {
            if let Some(outcome) = self.insert.observe(&event) {
                let _ = self.controller.answer_insert_state(outcome.into());
            }
            self.remember_task(&event);
            match &event {
                HostEvent::Connected { .. } => {
                    let _ = self.controller.session_status(true, None);
                    if self.overlay_enabled {
                        crate::overlay_native::set_state("ready");
                    }
                }
                HostEvent::LiveState(state) => {
                    self.live_audio_enabled = state.on;
                    let _ = self.controller.live_state(state.clone());
                    if self.overlay_enabled {
                        crate::overlay_native::set_state(if state.on { "live" } else { "ready" });
                    }
                    if !state.on && state.error.is_none() {
                        let _ = self.controller.live_finish_stop();
                    }
                }
                HostEvent::LiveActivity(activity) => {
                    let _ = self.controller.live_activity(activity.clone());
                }
                HostEvent::LiveTranscript(transcript) => {
                    let _ = self.controller.live_transcript(transcript.clone());
                }
                HostEvent::VoicePacket(packet) => {
                    if let Err(error) = self.controller.live_play(packet.generation, packet.pcm.clone()) {
                        let _ = self.controller.log("voice_dropped", error);
                    }
                }
                HostEvent::Say(text) => {
                    let _ = self.controller.speech_say(text.clone());
                    continue;
                }
                HostEvent::Confirm {
                    id,
                    summary,
                    countdown_s,
                    ..
                } => {
                    self.presented_confirm = Some(id.clone());
                    let _ = self.controller.set_confirm(Some(ConfirmPrompt {
                        id: id.clone(),
                        summary: summary.clone(),
                        countdown_s: *countdown_s,
                    }));
                }
                HostEvent::Show(line) => {
                    if !self.overlay_enabled {
                        let _ = self.controller.history_apply(event);
                        continue;
                    }
                    overlay_changed = true;
                    match win::probe::password_field_rects() {
                        Ok(hide) => {
                            let _ = crate::overlay_native::set_password_mask(&hide);
                            let _ = crate::overlay_native::show_line(line, &hide);
                            self.password_mask_failed = false;
                        }
                        Err(error) => {
                            crate::overlay_native::block_for_password_mask_failure();
                            self.password_mask_failed = true;
                            let _ = self.controller.log("overlay_password_mask_failed", error);
                        }
                    }
                }
                HostEvent::Ink(draw) => {
                    if !self.overlay_enabled {
                        let _ = self.controller.history_apply(event);
                        continue;
                    }
                    overlay_changed = true;
                    let restored_lesson_step = self.apply_lesson_step(draw);
                    match win::probe::password_field_rects() {
                        Ok(hidden) => {
                            let _ = crate::overlay_native::set_password_mask(&hidden);
                            if !restored_lesson_step {
                                let _ = crate::overlay_native::apply_draw(draw);
                            }
                            self.password_mask_failed = false;
                        }
                        Err(error) => {
                            crate::overlay_native::block_for_password_mask_failure();
                            self.password_mask_failed = true;
                            let _ = self.controller.log("overlay_password_mask_failed", error);
                        }
                    }
                }
                HostEvent::Error { code, message } => {
                    let _ = self.controller.session_status(true, Some(message.clone()));
                    let issue = crate::provider_health::classify(code, message);
                    let _ = self.controller.provider_health(issue);
                }
                HostEvent::Stopped => {
                    self.presented_confirm = None;
                    let _ = self.controller.set_confirm(None);
                    if self.live_is_active() {
                        let _ = self.controller.live_disconnected("user stopped the task");
                    }
                    if self.overlay_enabled {
                        crate::overlay_native::set_state("stopped");
                    }
                }
                _ => {}
            }
            let _ = self.controller.history_apply(event);
        }
        if overlay_changed && let Some(host) = self.host.as_mut() {
            host.invalidate_capture();
        }
    }

    fn sync_memory(&self, host: &mut Host<WsTransport>) {
        let text = self.memory_context();
        if let Err(error) = host.set_memory(&text) {
            let _ = self.controller.log("memory_sync_failed", error);
        }
    }

    fn memory_context(&self) -> String {
        if self.content_settings.current().memory_enabled {
            self.memory.context()
        } else {
            String::new()
        }
    }

    fn remember_task(&mut self, event: &HostEvent) {
        if !self.content_settings.current().memory_enabled {
            return;
        }
        let HostEvent::Task {
            task_id,
            state,
            title,
            origin,
            ..
        } = event
        else {
            return;
        };
        if state != "active" || *origin != Some(freefall_protocol::TaskOrigin::User) {
            return;
        }
        if !self.remembered_task_ids.insert(format!("{task_id:?}")) {
            return;
        }
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
            .unwrap_or_default();
        match self.memory.record(title, now_ms) {
            Ok(_) => {
                let text = self.memory_context();
                if let Some(host) = self.host.as_mut() {
                    if let Err(error) = host.set_memory(&text) {
                        let _ = self.controller.log("memory_sync_failed", error);
                    }
                }
            }
            Err(error) => {
                let _ = self.controller.log("memory_record_failed", error);
            }
        }
    }
}

fn pointer_position() -> Result<(f64, f64), String> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.map_err(|error| format!("cursor position unavailable: {error}"))?;
    Ok((f64::from(point.x), f64::from(point.y)))
}

fn push_to_talk_down(hotkey_down: bool, orb_voice_down: bool) -> bool {
    hotkey_down || orb_voice_down
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;

    use freefall_client_core::fakes;
    use freefall_client_core::protocol::Mode;

    use super::*;
    use crate::audio::AudioFactory;
    use crate::runtime::{ControllerClient, ControllerWorker, FeatureFlags, NoopEventSink};
    use crate::testing::{FakeAudioDevice, FakeClock};

    fn insert_command(cmd_id: &str, line: &str, mode: Mode) -> HostEvent {
        HostEvent::Commands(freefall_protocol::Commands {
            cmds: vec![freefall_protocol::WireCommand {
                cmd_id: cmd_id.into(),
                line: line.into(),
                seq: None,
                frame_seq: None,
                mode: Some(mode),
                target: None,
                element: None,
                confirmed: None,
                image: None,
                ax_only: None,
            }],
            frame_seq: None,
            turn: None,
        })
    }

    fn command_result(cmd_id: &str, ok: bool) -> HostEvent {
        HostEvent::CommandResult(freefall_protocol::CommandResult {
            cmd_id: cmd_id.into(),
            ok,
            at: 1.0,
            error: (!ok).then(|| "failed".into()),
            observed: None,
        })
    }

    #[test]
    fn insert_result_tracks_the_type_command_and_dry_run_mode() {
        let mut pending = PendingInsert::default();
        pending.begin();
        assert_eq!(
            pending.observe(&insert_command("other", "click \"Send\"", Mode::Drive)),
            None
        );
        assert!(pending.is_pending());
        assert_eq!(
            pending.observe(&insert_command("insert-1", "type \"hello\"", Mode::DryRun)),
            None
        );
        assert_eq!(
            pending.observe(&command_result("insert-1", true)),
            Some(InsertOutcome::Planned)
        );
        assert!(!pending.is_pending());

        pending.begin();
        let _ = pending.observe(&insert_command("insert-2", "type \"hello\"", Mode::Drive));
        assert_eq!(
            pending.observe(&command_result("insert-2", true)),
            Some(InsertOutcome::Inserted)
        );
    }

    #[test]
    fn insert_fails_closed_on_error_failed_result_or_stop() {
        let mut pending = PendingInsert::default();
        pending.begin();
        assert_eq!(
            pending.observe(&HostEvent::Error {
                code: "insert".into(),
                message: "Insert did not run".into()
            }),
            Some(InsertOutcome::Failed)
        );
        assert!(!pending.is_pending());

        pending.begin();
        let _ = pending.observe(&insert_command("insert-3", "type \"hello\"", Mode::Drive));
        assert_eq!(
            pending.observe(&command_result("insert-3", false)),
            Some(InsertOutcome::Failed)
        );

        pending.begin();
        assert_eq!(pending.observe(&HostEvent::Stopped), Some(InsertOutcome::Failed));
        assert!(!pending.is_pending());
    }

    #[test]
    fn lesson_navigation_tracks_steps_and_boundaries() {
        let mut lesson = Lesson::default();
        assert_eq!(lesson.ui(), TeachingUi::default());
        assert!(matches!(lesson.begin(1), LessonChange::New));
        assert_eq!(
            lesson.ui(),
            TeachingUi {
                active: true,
                step: Some(1),
                position: 1,
                total: 1,
            }
        );
        assert!(matches!(lesson.begin(2), LessonChange::New));
        assert_eq!(lesson.ui().total, 2);
        assert_eq!(lesson.ui().step, Some(2));
        assert!(matches!(lesson.begin(2), LessonChange::Same));
        assert!(lesson.move_by(1, None).is_none());
        assert!(lesson.move_by(-1, None).is_some());
        assert_eq!(lesson.ui().step, Some(1));
        assert!(lesson.move_by(-1, None).is_none());
        assert_eq!(lesson.ui().position, 1);
        lesson.clear();
        assert_eq!(lesson.ui(), TeachingUi::default());
    }

    #[test]
    fn cleared_core_confirmation_removes_the_stale_ui_prompt() {
        let directory = std::env::temp_dir().join(format!(
            "freefall-confirm-cleanup-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let factory: AudioFactory = Arc::new(|| Ok(Box::new(FakeAudioDevice::default())));
        let controller_worker = ControllerWorker::start(
            crate::initial_snapshot(None, FeatureFlags::disabled()),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(FakeClock::new(10)),
            Arc::new(NoopEventSink),
            factory,
        )
        .unwrap();
        let controller = controller_worker.client();
        controller
            .set_confirm(Some(ConfirmPrompt {
                id: "confirm-1".into(),
                summary: "type a test value".into(),
                countdown_s: 10.0,
            }))
            .unwrap();
        let mut worker = Worker {
            controller: controller.clone(),
            host: None,
            live_audio_enabled: false,
            push_to_talk: false,
            voice_retry_after: Instant::now(),
            voice_failure_reported: false,
            overlay_enabled: false,
            private_mode: false,
            drawing_capture: Some(false),
            mode: Mode::DryRun,
            last_password_check: Instant::now(),
            password_mask_failed: false,
            lesson: Lesson::default(),
            memory: Arc::new(MemoryStore::load(directory.join("memory.json"))),
            content_settings: Arc::new(ContentSettingsStore::load(directory.join("content.json"))),
            safety_settings: Arc::new(SafetySettingsStore::load(directory.join("safety.json"))),
            remembered_task_ids: HashSet::new(),
            insert: PendingInsert::default(),
            presented_confirm: Some("confirm-1".into()),
        };

        assert!(controller.snapshot().unwrap().pending_confirm.is_some());
        worker.reconcile_presented_confirm();
        assert!(worker.presented_confirm.is_none());
        assert!(controller.snapshot().unwrap().pending_confirm.is_none());

        drop(worker);
        controller_worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn resume_live_stays_fail_closed_until_session_consent_is_granted() {
        let directory = std::env::temp_dir().join(format!(
            "freefall-live-resume-consent-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let factory: AudioFactory = Arc::new(|| Ok(Box::new(FakeAudioDevice::default())));
        let controller_worker = ControllerWorker::start(
            crate::initial_snapshot(
                None,
                FeatureFlags {
                    live_duplex: true,
                    ..FeatureFlags::disabled()
                },
            ),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(FakeClock::new(10)),
            Arc::new(NoopEventSink),
            factory,
        )
        .unwrap();
        let controller = controller_worker.client();
        controller.request_consent().unwrap();
        controller.approve_consent().unwrap();
        // A separate Live consent gate is still outstanding.
        controller.live_start().unwrap();
        assert_eq!(
            controller.snapshot().unwrap().live.phase,
            crate::live::LivePhase::AwaitingConsent
        );

        let mut worker = Worker {
            controller: controller.clone(),
            host: None,
            live_audio_enabled: false,
            push_to_talk: false,
            voice_retry_after: Instant::now(),
            voice_failure_reported: false,
            overlay_enabled: false,
            private_mode: false,
            drawing_capture: Some(false),
            mode: Mode::DryRun,
            last_password_check: Instant::now(),
            password_mask_failed: false,
            lesson: Lesson::default(),
            memory: Arc::new(MemoryStore::load(directory.join("memory.json"))),
            content_settings: Arc::new(ContentSettingsStore::load(directory.join("content.json"))),
            safety_settings: Arc::new(SafetySettingsStore::load(directory.join("safety.json"))),
            remembered_task_ids: HashSet::new(),
            insert: PendingInsert::default(),
            presented_confirm: None,
        };
        worker.resume_live(None).unwrap();
        assert_eq!(
            controller.snapshot().unwrap().live.phase,
            crate::live::LivePhase::AwaitingConsent
        );
        controller_worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    struct FakeBrain {
        child: Child,
        url: String,
    }

    impl Drop for FakeBrain {
        fn drop(&mut self) {
            drop(self.child.stdin.take());
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = self.child.try_wait() {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn fake_brain() -> Option<FakeBrain> {
        fake_brain_with_owner(None)
    }

    fn fake_brain_with_owner(owner_token: Option<&str>) -> Option<FakeBrain> {
        let Ok(python) = std::env::var("FREEFALL_PYTHON") else {
            return None;
        };
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let data = std::env::temp_dir().join(format!(
            "freefall-windows-session-brain-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&data).unwrap();
        let mut command = Command::new(python);
        command
            .arg(root.join("clients/scripts/fake_brain.py"))
            .arg("--data-dir")
            .arg(&data)
            .current_dir(&root)
            .env_remove("OPENAI_API_KEY")
            .env_remove("GEMINI_API_KEY")
            .env_remove("OPENROUTER_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if let Some(token) = owner_token {
            command.env("FREEFALL_OWNER_TOKEN", token);
        } else {
            command.env_remove("FREEFALL_OWNER_TOKEN");
        }
        let mut child = command.spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line
            .trim()
            .strip_prefix("PORT ")
            .unwrap_or_else(|| panic!("fake brain said {line:?}"));
        Some(FakeBrain {
            child,
            url: format!("ws://127.0.0.1:{port}/v1/session"),
        })
    }

    fn test_worker(
        controller: ControllerClient,
        directory: &std::path::Path,
        mode: Mode,
        host: Option<Host<WsTransport>>,
    ) -> Worker {
        Worker {
            controller,
            host,
            live_audio_enabled: false,
            push_to_talk: false,
            voice_retry_after: Instant::now(),
            voice_failure_reported: false,
            overlay_enabled: false,
            private_mode: false,
            drawing_capture: Some(false),
            mode,
            last_password_check: Instant::now(),
            password_mask_failed: false,
            lesson: Lesson::default(),
            memory: Arc::new(MemoryStore::load(directory.join("memory.json"))),
            content_settings: Arc::new(ContentSettingsStore::load(directory.join("content.json"))),
            safety_settings: Arc::new(SafetySettingsStore::load(directory.join("safety.json"))),
            remembered_task_ids: HashSet::new(),
            insert: PendingInsert::default(),
            presented_confirm: None,
        }
    }

    fn square_pcm_100ms() -> Vec<u8> {
        let mut pcm = Vec::with_capacity(4800);
        for sample in 0..2400i32 {
            let value: i16 = if (sample / 24) % 2 == 0 { 3000 } else { -3000 };
            pcm.extend_from_slice(&value.to_le_bytes());
        }
        pcm
    }

    fn wait_until(
        worker: &mut Worker,
        controller: &crate::runtime::ControllerClient,
        label: &str,
        mut ready: impl FnMut(&crate::runtime::AppSnapshot) -> bool,
    ) -> crate::runtime::AppSnapshot {
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            worker.tick();
            let snapshot = controller.snapshot().unwrap();
            if ready(&snapshot) {
                return snapshot;
            }
            thread::sleep(Duration::from_millis(30));
        }
        panic!("timed out waiting for {label}");
    }

    #[test]
    fn real_brain_text_voice_and_fake_live_are_serial_through_the_windows_worker() {
        let Some(brain) = fake_brain() else {
            return;
        };
        let device = FakeAudioDevice::default();
        let captured = device.clone();
        let factory: AudioFactory = Arc::new(move || Ok(Box::new(captured.clone())));
        let directory = std::env::temp_dir().join(format!(
            "freefall-session-integration-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let controller_worker = ControllerWorker::start(
            crate::initial_snapshot(
                None,
                FeatureFlags {
                    live_duplex: true,
                    history_v2: true,
                    ..FeatureFlags::default()
                },
            ),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(FakeClock::new(10)),
            Arc::new(NoopEventSink),
            factory,
        )
        .unwrap();
        let controller = controller_worker.client();
        controller.request_consent().unwrap();
        controller.approve_consent().unwrap();

        let mut options = HostOptions::new(freefall_windows::CLIENT_NAME, &brain.url);
        options.mode = Mode::DryRun;
        options.draw = false;
        options.live = true;
        let (host, initial) = Host::connect(options, fakes::backends(None).0, Box::new(Vec::new)).unwrap();
        controller.session_status(true, None).unwrap();
        let mut worker = Worker {
            controller: controller.clone(),
            host: Some(host),
            live_audio_enabled: false,
            push_to_talk: false,
            voice_retry_after: Instant::now(),
            voice_failure_reported: false,
            overlay_enabled: false,
            private_mode: false,
            drawing_capture: Some(false),
            mode: Mode::DryRun,
            last_password_check: Instant::now(),
            password_mask_failed: false,
            lesson: Lesson::default(),
            memory: Arc::new(MemoryStore::load(directory.join("memory.json"))),
            content_settings: Arc::new(ContentSettingsStore::load(directory.join("content.json"))),
            safety_settings: Arc::new(SafetySettingsStore::load(directory.join("safety.json"))),
            remembered_task_ids: HashSet::new(),
            insert: PendingInsert::default(),
            presented_confirm: None,
        };
        worker.forward(initial);

        controller.set_hotkey(true).unwrap();
        worker.tick();
        device.open_capture();
        device.open_render();
        device.push_capture(square_pcm_100ms());
        worker.tick();
        controller.set_hotkey(false).unwrap();
        worker.tick();
        wait_until(&mut worker, &controller, "voice task history", |_| {
            controller
                .history_list("")
                .unwrap()
                .iter()
                .any(|task| task.state == "done" && task.title.to_lowercase().contains("search"))
        });
        assert!(!device.counters().2 && !device.counters().3);

        worker.submit("show me a dry run").unwrap();
        wait_until(&mut worker, &controller, "text task history", |_| {
            controller
                .history_list("")
                .unwrap()
                .iter()
                .filter(|task| task.state == "done")
                .count()
                >= 2
        });

        let waiting = controller.live_start().unwrap();
        assert_eq!(waiting.live.phase, crate::live::LivePhase::AwaitingConsent);
        let starting = controller.live_consent().unwrap();
        assert_eq!(starting.live.phase, crate::live::LivePhase::Starting);
        worker
            .host
            .as_mut()
            .unwrap()
            .live_start_at(true, Some("fake:live"), starting.live.generation)
            .unwrap();
        wait_until(&mut worker, &controller, "fake Live on", |snapshot| {
            matches!(
                snapshot.live.phase,
                crate::live::LivePhase::On | crate::live::LivePhase::SilentObserving
            )
        });

        device.push_capture(square_pcm_100ms());
        worker.tick();
        for _ in 0..6 {
            thread::sleep(Duration::from_millis(60));
            device.push_capture(vec![0u8; 4800]);
            worker.tick();
        }
        let mut voice_packets = 0usize;
        let live = wait_until(&mut worker, &controller, "Live transcript and voice", |snapshot| {
            let user = snapshot
                .live
                .transcripts
                .iter()
                .any(|line| line.role == "user" && line.final_ && line.text.contains("(utterance 1)"));
            let agent = snapshot
                .live
                .transcripts
                .iter()
                .any(|line| line.role == "agent" && line.final_ && line.text.contains("ok"));
            user && agent
        });
        assert!(live.live.generation >= starting.live.generation);
        while device.next_output().is_some() {
            voice_packets += 1;
        }
        assert!(voice_packets > 0, "fake Live returned no playable voice");

        let stopped = controller.live_stop().unwrap();
        worker
            .host
            .as_mut()
            .unwrap()
            .live_stop_at(stopped.live.generation)
            .unwrap();
        wait_until(&mut worker, &controller, "fake Live off", |snapshot| {
            snapshot.live.phase == crate::live::LivePhase::Off
        });
        assert_eq!(device.next_output(), None);
        assert!(!device.counters().2 && !device.counters().3);

        worker.disconnect();
        assert!(!controller.snapshot().unwrap().connected);
        assert_eq!(controller.history_list("").unwrap().len(), 2);

        let mut reconnect = HostOptions::new(freefall_windows::CLIENT_NAME, &brain.url);
        reconnect.mode = Mode::DryRun;
        reconnect.live = true;
        let (host, initial) = Host::connect(reconnect, fakes::backends(None).0, Box::new(Vec::new)).unwrap();
        worker.host = Some(host);
        controller.session_status(true, None).unwrap();
        worker.forward(initial);
        worker.submit("show me a dry run").unwrap();
        wait_until(&mut worker, &controller, "post-reconnect task", |_| {
            controller
                .history_list("")
                .unwrap()
                .iter()
                .filter(|task| task.state == "done")
                .count()
                >= 3
        });
        assert!(controller.snapshot().unwrap().connected);

        drop(worker);
        controller_worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn revoking_drive_stops_its_session_and_keeps_other_modes_connected() {
        let directory = std::env::temp_dir().join(format!(
            "freefall-drive-revocation-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let factory: AudioFactory = Arc::new(|| Ok(Box::new(FakeAudioDevice::default())));
        let controller_worker = ControllerWorker::start(
            crate::initial_snapshot(None, FeatureFlags::disabled()),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(FakeClock::new(10)),
            Arc::new(NoopEventSink),
            factory,
        )
        .unwrap();
        let controller = controller_worker.client();
        controller.request_consent().unwrap();
        controller.approve_consent().unwrap();
        controller.request_drive_consent().unwrap();
        controller.approve_drive_consent().unwrap();
        controller.session_status_with_mode(true, "drive", None).unwrap();

        let mut simulated = test_worker(controller.clone(), &directory, Mode::Drive, None);
        simulated.insert.begin();
        simulated.revoke_drive();
        let revoked = controller.deny_drive_consent().unwrap();
        assert!(!revoked.connected);
        assert_eq!(revoked.session_mode, "dry-run");
        assert!(!revoked.drive_consented);
        assert_eq!(revoked.answer_insert, AnswerInsertUi::Failed);
        assert_eq!(simulated.mode, Mode::DryRun);
        assert!(simulated.host.is_none());

        controller.request_drive_consent().unwrap();
        controller.approve_drive_consent().unwrap();
        controller.session_status_with_mode(true, "guide", None).unwrap();
        let mut guide = test_worker(controller.clone(), &directory, Mode::Guide, None);
        guide.revoke_drive();
        let kept = controller.snapshot().unwrap();
        assert!(kept.connected);
        assert_eq!(kept.session_mode, "guide");
        assert_eq!(guide.mode, Mode::Guide);
        drop(guide);
        drop(simulated);

        let owner_token = format!("test-drive-owner-token-{}-0123456789abcdef", std::process::id());
        if let Some(brain) = fake_brain_with_owner(Some(&owner_token)) {
            let mut options = HostOptions::new(freefall_windows::CLIENT_NAME, &brain.url);
            options.mode = Mode::Drive;
            options.allow_drive = true;
            options.owner_token = Some(owner_token);
            let (host, initial) = Host::connect(options, fakes::backends(None).0, Box::new(Vec::new)).unwrap();
            controller.session_status_with_mode(true, "drive", None).unwrap();
            let mut active = test_worker(controller.clone(), &directory, Mode::Drive, Some(host));
            active.forward(initial);
            assert!(active.host.is_some());
            active.revoke_drive();
            let after = controller.snapshot().unwrap();
            assert!(active.host.is_none());
            assert_eq!(active.mode, Mode::DryRun);
            assert!(!after.connected);
            assert_eq!(after.session_mode, "dry-run");
            drop(active);
        }

        controller_worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn push_to_talk_combines_independent_hotkey_and_orb_sources() {
        assert!(!push_to_talk_down(false, false));
        assert!(push_to_talk_down(true, false));
        assert!(push_to_talk_down(false, true));
        assert!(push_to_talk_down(true, true));
        assert!(
            push_to_talk_down(true, false),
            "releasing the orb must not stop a held shortcut"
        );
        assert!(
            push_to_talk_down(false, true),
            "releasing the shortcut must not stop an active orb turn"
        );
    }
}
