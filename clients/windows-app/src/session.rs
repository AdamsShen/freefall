use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use freefall_client_core::host::{Host, HostEvent, HostOptions};
use freefall_client_core::protocol::Mode;
use freefall_client_core::transport::WsTransport;
use freefall_protocol::{InkDraw, InkShape};
use freefall_windows::win;
use freefall_windows::win::monitor::Monitor;
use serde::Serialize;

use crate::rich_overlay::SavedOverlay;
use crate::runtime::{ConfirmPrompt, ControllerClient};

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
    Confirm {
        id: String,
        approved: bool,
    },
    DrawEvent {
        kind: String,
        ids: Vec<String>,
    },
    LessonPrevious,
    LessonNext,
    Stop,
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

    pub fn confirm(&self, id: impl Into<String>, approved: bool) -> Result<(), String> {
        self.send(SessionCommand::Confirm {
            id: id.into(),
            approved,
        })
    }

    pub fn draw_event(&self, kind: impl Into<String>, ids: Vec<String>) -> Result<(), String> {
        self.send(SessionCommand::DrawEvent { kind: kind.into(), ids })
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
    pub fn start(controller: ControllerClient) -> Result<Self, String> {
        let (commands, receiver) = mpsc::sync_channel(64);
        thread::Builder::new()
            .name("freefall-session".into())
            .spawn(move || run(receiver, controller))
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

fn run(commands: Receiver<SessionCommand>, controller: ControllerClient) {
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
                worker.disconnect();
                let mut result = worker.connect(&url, &mode, private, owner_token);
                if result.is_ok()
                    && let Some(provider) = resume_live
                    && let Err(error) = worker.resume_live(Some(provider))
                {
                    let _ = worker.controller.live_disconnected(error.clone());
                    result = Err(error);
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
                    let _ = worker.controller.session_status(true, Some(error));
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
            Ok(SessionCommand::Confirm { id, approved }) => {
                if let Some(host) = worker.host.as_mut() {
                    let error = host.reply_confirm(&id, approved).err();
                    let _ = worker.controller.history_confirmation(&id);
                    let _ = worker.controller.set_confirm(None);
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
            Ok(SessionCommand::LessonPrevious) => worker.move_lesson(-1),
            Ok(SessionCommand::LessonNext) => worker.move_lesson(1),
            Ok(SessionCommand::Stop) => {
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
        options.owner_token = owner_token;
        options.private = private;
        options.target = target;
        options.ask_confirm = true;
        options.hide_password_managers = true;
        options.display = Some(display);
        options.allow_drive = mode == Mode::Drive && snapshot.drive_consented;
        options.draw = snapshot.features.rich_overlay;
        options.live = snapshot.features.live_duplex;
        self.overlay_enabled = snapshot.features.rich_overlay;
        self.private_mode = options.private.is_some();
        self.mode = mode;
        self.last_password_check = Instant::now();
        crate::overlay_native::clear_password_mask();
        let monitor = Monitor::start()?;
        let (mut host, initial) = Host::connect(options, backends, Box::new(move || monitor.drain()))?;
        self.host = Some(host);
        let _ = self.controller.session_status(true, None);
        self.forward(initial);
        Ok(())
    }

    fn resume_live(&mut self, provider: Option<String>) -> Result<(), String> {
        let snapshot = self.controller.live_start()?;
        let host = self.host.as_mut().ok_or("not connected")?;
        host.live_start_at(true, provider.as_deref(), snapshot.live.generation)
    }

    fn disconnect(&mut self) {
        self.release_push_to_talk(false);
        let live_active = self.live_is_active();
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
        self.publish_lesson_ui();
        let _ = self.controller.session_status(false, None);
        let _ = self.controller.set_confirm(None);
    }

    fn live_is_active(&self) -> bool {
        self.controller
            .snapshot()
            .map(|snapshot| {
                !matches!(
                    snapshot.live.phase,
                    crate::live::LivePhase::Off
                        | crate::live::LivePhase::Failed
                        | crate::live::LivePhase::Stopping
                )
            })
            .unwrap_or(false)
    }

    fn submit(&mut self, text: &str) -> Result<(), String> {
        let snapshot = self.controller.snapshot()?;
        if !snapshot.consented || !snapshot.screen_shared {
            return Err("screen sharing was not approved".into());
        }
        let events = self.host.as_mut().ok_or("not connected")?.submit(text)?;
        self.forward(events);
        let _ = self.controller.session_status(true, None);
        Ok(())
    }

    fn tick(&mut self) {
        let mut hotkey_down = false;
        let mut voice_available = false;
        self.refresh_password_mask();
        if let Ok(snapshot) = self.controller.snapshot() {
            hotkey_down = snapshot.hotkey_down;
            voice_available = snapshot.features.live_duplex
                && snapshot.consented
                && snapshot.connected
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
        let Some(host) = self.host.as_mut() else {
            return;
        };
        match host.poll(Duration::from_millis(5)) {
            Ok(events) => self.forward(events),
            Err(error) => {
                self.host = None;
                self.live_audio_enabled = false;
                self.release_push_to_talk(false);
                if self.live_is_active() {
                    let _ = self.controller.live_disconnected(error.clone());
                }
                let _ = self.controller.session_status(false, Some(error));
                return;
            }
        }
        self.sync_push_to_talk(hotkey_down && voice_available);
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
                HostEvent::Error { message, .. } => {
                    let _ = self.controller.session_status(true, Some(message.clone()));
                }
                HostEvent::Stopped => {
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
}

fn pointer_position() -> Result<(f64, f64), String> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.map_err(|error| format!("cursor position unavailable: {error}"))?;
    Ok((f64::from(point.x), f64::from(point.y)))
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
    use crate::runtime::{ControllerWorker, FeatureFlags, NoopEventSink};
    use crate::testing::{FakeAudioDevice, FakeClock};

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
        let mut child = Command::new(python)
            .arg(root.join("clients/scripts/fake_brain.py"))
            .arg("--data-dir")
            .arg(&data)
            .current_dir(&root)
            .env_remove("OPENAI_API_KEY")
            .env_remove("GEMINI_API_KEY")
            .env_remove("OPENROUTER_API_KEY")
            .env_remove("FREEFALL_OWNER_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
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
}
