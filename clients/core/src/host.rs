//! A session the app can drive: connect, submit, poll, stop, switch mode.
//!
//! The command line still runs one request and exits. This host keeps the
//! session open and turns brain events into callbacks the window can show.
//! Drive stays refused until the app has a consent flow.

use std::time::{Duration, Instant};

use crate::backend::Backends;
use crate::disclosure;
use crate::playback::VoicePacket;
use crate::privacy::{CaptureScope, TargetBinding, private_display};
use crate::protocol::{
    BrainEvent, ClockReport, Commands, InkDraw, LiveActivity, LiveState, LiveTranscript, Mode, SafetyEvent, SessionCreated,
    TaskId, TaskNotes, TaskOrigin,
};
use crate::safety::ConfirmPolicy;
use crate::session::{Client, ClientConfig, UserMonitor};
use crate::transport::{Transport, WsTransport};

/// What the window shows. Typed text is not included.
#[derive(Debug, Clone, PartialEq)]
pub enum HostEvent {
    Connected {
        session: String,
        brain: String,
        disclosure: String,
    },
    Label(String),
    Say(String),
    Task {
        task_id: TaskId,
        state: String,
        title: String,
        notes: Vec<String>,
        origin: Option<TaskOrigin>,
    },
    Commands(Commands),
    CommandResult(crate::protocol::CommandResult),
    SafetyStarted(SafetyEvent),
    SafetyFinished(SafetyEvent),
    Clock(ClockReport),
    LiveState(LiveState),
    LiveTranscript(LiveTranscript),
    LiveActivity(LiveActivity),
    Confirm {
        id: String,
        cmd_id: Option<String>,
        summary: String,
        countdown_s: f64,
    },
    Ink(InkDraw),
    Point {
        shape: String,
        x: Option<f64>,
        y: Option<f64>,
    },
    /// A draw or point line, in frame pixels.
    Show(String),
    /// Agent speech waiting to be played.
    Voice(Vec<u8>),
    /// Agent speech with a local playback generation and provider media sequence.
    VoicePacket(VoicePacket),
    Error {
        code: String,
        message: String,
    },
    Command {
        id: String,
        ok: bool,
        error: Option<String>,
    },
    Stopped,
    Log(String),
}

/// How to open a session. `drive` is rejected by [`Host::connect`].
#[derive(Debug, Clone)]
pub struct HostOptions {
    pub client_name: String,
    pub brain: String,
    pub mode: Mode,
    pub private: Option<String>,
    pub target: Option<TargetBinding>,
    pub hide_password_managers: bool,
    pub owner_token: Option<String>,
    /// The app asks. The command line keeps the default deny.
    pub ask_confirm: bool,
    /// Full-screen display. None keeps the session default.
    pub display: Option<u32>,
    /// The app's Drive consent. The command line never sets this.
    pub allow_drive: bool,
    pub draw: bool,
    pub live: bool,
    /// Let the brain include notes for the app currently in front or targeted.
    pub app_notes: bool,
    /// Ask before ordinary risky actions. Destructive confirmations still apply.
    pub confirmations: bool,
    /// Client-side cap before an unanswered confirmation is denied.
    pub confirm_countdown: f64,
    pub pointer_tolerance: crate::safety::PointerTolerance,
}

impl HostOptions {
    pub fn new(client_name: &str, brain: &str) -> Self {
        Self {
            client_name: client_name.into(),
            brain: brain.into(),
            mode: Mode::DryRun,
            private: None,
            target: None,
            hide_password_managers: true,
            owner_token: None,
            ask_confirm: false,
            display: None,
            allow_drive: false,
            draw: false,
            live: false,
            app_notes: true,
            confirmations: true,
            confirm_countdown: 3.0,
            pointer_tolerance: crate::safety::PointerTolerance::Standard,
        }
    }
}

pub struct Host<T: Transport> {
    client: Client<T>,
    options: HostOptions,
    seen_results: usize,
    seen_log: usize,
    last_frame: Instant,
    task_open: bool,
    live_active: bool,
    reported_stop: bool,
}

impl Host<WsTransport> {
    /// Connect to the brain and open a session. Sends no frame.
    pub fn connect(
        options: HostOptions,
        backends: Backends,
        monitor: UserMonitor,
    ) -> Result<(Self, Vec<HostEvent>), String> {
        let transport = WsTransport::connect(&options.brain, Duration::from_secs(5))?;
        Self::connect_with(options, transport, backends, monitor)
    }
}

impl<T: Transport> Host<T> {
    pub fn connect_with(
        options: HostOptions,
        transport: T,
        backends: Backends,
        monitor: UserMonitor,
    ) -> Result<(Self, Vec<HostEvent>), String> {
        if options.mode == Mode::Drive && !options.allow_drive {
            return Err("drive mode needs the app's consent flow, which this host does not have yet".into());
        }
        if options.mode == Mode::Background && options.private.is_none() {
            return Err("background mode acts on one app: name the app first".into());
        }
        let mut cfg = ClientConfig::new(&options.client_name);
        cfg.mode = options.mode;
        cfg.hide_password_managers = options.hide_password_managers;
        cfg.owner_token = options.owner_token.clone();
        cfg.app_notes = options.app_notes;
        cfg.confirmations = options.confirmations;
        cfg.confirm_countdown = options.confirm_countdown.clamp(1.0, 10.0);
        cfg.pointer_tolerance = options.pointer_tolerance;
        cfg.confirm = if options.ask_confirm {
            ConfirmPolicy::Ask
        } else {
            ConfirmPolicy::Deny
        };
        cfg.drive_consent = options.mode == Mode::Drive && options.allow_drive;
        cfg.draw = options.draw;
        cfg.live = options.live;
        if let Some(name) = &options.private {
            let target = options.target.ok_or("background mode needs the app instance to bind")?;
            let display = match backends.capture.displays().as_slice() {
                [] => return Err("no display".into()),
                [only] => only.id,
                displays if cfg.platform.as_deref() == Some("windows") => {
                    private_display(target, displays, &backends.capture.windows())
                        .ok_or_else(|| format!("no visible window of {name:?} on any display"))?
                }
                _ => 1,
            };
            cfg.scope = CaptureScope::Private {
                display,
                binding: target,
                name: name.clone(),
            };
        } else if let Some(display) = options.display {
            cfg.scope = CaptureScope::FullScreen { display };
        }
        let mut client = Client::new(cfg, transport, backends);
        client.set_user_monitor(monitor);
        let created = client.start(Duration::from_secs(5))?;
        let events = vec![connected(&created)];
        Ok((
            Self {
                client,
                options,
                seen_results: 0,
                seen_log: 0,
                last_frame: Instant::now(),
                task_open: false,
                live_active: false,
                reported_stop: false,
            },
            events,
        ))
    }

    pub fn mode(&self) -> Mode {
        self.options.mode
    }

    pub fn task_open(&self) -> bool {
        self.task_open
    }

    /// Capture once, then send the request. A blank request sends nothing.
    pub fn submit(&mut self, text: &str) -> Result<Vec<HostEvent>, String> {
        self.submit_inner(text, false)
    }

    /// Re-run a safe saved title in Dry-run only. The explicit `replay` flag
    /// is sent on the wire; a connected non-Dry-run session refuses locally.
    pub fn submit_replay(&mut self, text: &str) -> Result<Vec<HostEvent>, String> {
        if self.options.mode != Mode::DryRun {
            return Err("history replay is only allowed on a Dry-run session".into());
        }
        self.submit_inner(text, true)
    }

    /// Ask the brain to type an answer into the focused field after the app
    /// yields foreground. Mode, consent, focus, confirmations and privacy are
    /// enforced by the brain and this client's normal command path.
    pub fn insert_answer(&mut self, text: &str) -> Result<bool, String> {
        if self.client.stopped() {
            return Err("stopped: Esc pressed twice".into());
        }
        if self.task_open {
            return Err("wait for the current task to finish before inserting".into());
        }
        if !self.client.capture_once()? {
            return Ok(false);
        }
        self.client.insert_answer(text)
    }

    pub fn pending_confirm_id(&self) -> Option<&str> {
        self.client
            .pending_confirm()
            .map(|confirmation| confirmation.confirm_id.as_str())
    }

    pub fn set_pointer_tolerance(&mut self, tolerance: crate::safety::PointerTolerance) {
        self.options.pointer_tolerance = tolerance;
        self.client.set_pointer_tolerance(tolerance);
    }

    fn submit_inner(&mut self, text: &str, replay: bool) -> Result<Vec<HostEvent>, String> {
        if text.trim().is_empty() {
            return Err("the request is empty".into());
        }
        if self.client.stopped() {
            return Err("stopped: Esc pressed twice".into());
        }
        if self.task_open {
            return Err("a task is already running".into());
        }
        self.client.capture_once()?;
        if replay {
            self.client.send_replay(text.trim())?;
        } else {
            self.client.send_text(text.trim())?;
        }
        self.task_open = true;
        self.last_frame = Instant::now();
        Ok(self.drain_local())
    }

    /// Read the brain, refresh the frame about once a second, and return what changed.
    pub fn poll(&mut self, timeout: Duration) -> Result<Vec<HostEvent>, String> {
        self.client.poll_user()?;
        let mut events = Vec::new();
        if self.client.stopped() && !self.reported_stop {
            self.reported_stop = true;
            self.task_open = false;
            self.live_active = false;
            events.push(HostEvent::Stopped);
        }
        if let Some(event) = self.client.pump(timeout)? {
            events.extend(self.from_brain(event));
        }
        if (self.task_open || self.live_active) && self.last_frame.elapsed() >= Duration::from_secs(1) {
            self.client.capture_once()?;
            self.last_frame = Instant::now();
        }
        // The machine may have changed without a command (the user switched
        // apps). The session sends a report only when something changed.
        self.client.publish_state(false)?;
        events.extend(self.drain_local());
        Ok(events)
    }

    pub fn reply_confirm(&mut self, confirm_id: &str, approved: bool) -> Result<(), String> {
        self.client.reply_confirm(confirm_id, approved)
    }

    pub fn set_confirm_countdown(&mut self, seconds: f64) {
        self.client.set_confirm_countdown(seconds);
    }

    /// Capture the context frame for a push-to-talk utterance. No audio is sent.
    pub fn capture_once(&mut self) -> Result<Vec<HostEvent>, String> {
        self.client.capture_once()?;
        self.last_frame = Instant::now();
        Ok(self.drain_local())
    }

    pub fn send_audio(&mut self, pcm: &[u8]) -> Result<(), String> {
        self.client.send_audio(pcm)
    }

    pub fn end_audio(&mut self, x: f64, y: f64) -> Result<(), String> {
        self.client.end_audio(x, y)
    }

    pub fn live_start(&mut self, speak: bool) -> Result<(), String> {
        self.live_start_with(speak, None)
    }

    pub fn live_start_with(&mut self, speak: bool, provider: Option<&str>) -> Result<(), String> {
        let started = self.client.live_start_with(speak, provider);
        self.after_live_start(started)
    }

    pub fn live_start_at(&mut self, speak: bool, provider: Option<&str>, generation: u64) -> Result<(), String> {
        let started = self.client.live_start_at(speak, provider, generation);
        self.after_live_start(started)
    }

    pub fn live_stop(&mut self) -> Result<(), String> {
        let stopped = self.client.live_stop();
        self.live_active = false;
        stopped
    }

    pub fn live_stop_at(&mut self, generation: u64) -> Result<(), String> {
        let stopped = self.client.live_stop_at(generation);
        self.live_active = false;
        stopped
    }

    fn after_live_start(&mut self, started: Result<(), String>) -> Result<(), String> {
        started?;
        self.live_active = true;
        if let Err(error) = self.client.capture_once() {
            let _ = self.client.live_stop();
            self.live_active = false;
            return Err(error);
        }
        self.last_frame = Instant::now();
        Ok(())
    }

    pub fn draw_event(&mut self, kind: &str, ids: &[String], by: &str) -> Result<(), String> {
        self.client.draw_event(kind, ids, by)
    }

    pub fn invalidate_capture(&mut self) {
        self.client.invalidate_capture();
    }

    /// Stop the open task the way Esc twice does. The session stays stopped.
    pub fn stop(&mut self) -> Result<Vec<HostEvent>, String> {
        use crate::safety::{UserEvent, UserEventKind};
        let esc = |t| UserEvent {
            kind: UserEventKind::KeyDown { escape: true },
            tag: 0,
            t,
        };
        self.client.on_user_event(esc(0.0))?;
        self.client.on_user_event(esc(0.2))?;
        self.task_open = false;
        self.live_active = false;
        self.reported_stop = true;
        let mut events = vec![HostEvent::Stopped];
        events.extend(self.drain_local());
        Ok(events)
    }

    /// Replace the planner's short local-memory context for this session.
    pub fn set_memory(&mut self, text: &str) -> Result<(), String> {
        self.client.set_memory(text)
    }

    fn from_brain(&mut self, event: BrainEvent) -> Vec<HostEvent> {
        match event {
            BrainEvent::Label(label) => vec![HostEvent::Label(label.label)],
            BrainEvent::Say(say) => vec![HostEvent::Say(say.text)],
            BrainEvent::TaskUpdated(task) => {
                if matches!(task.state.as_str(), "done" | "stopped") {
                    self.task_open = false;
                }
                let notes = task
                    .notes
                    .as_ref()
                    .map(TaskNotes::lines)
                    .unwrap_or_default()
                    .into_iter()
                    .map(str::to_string)
                    .collect();
                vec![HostEvent::Task {
                    task_id: task.task_id,
                    state: task.state,
                    title: task.title,
                    notes,
                    origin: task.origin,
                }]
            }
            BrainEvent::Commands(commands) => vec![HostEvent::Commands(commands)],
            BrainEvent::SafetyStarted(event) => vec![HostEvent::SafetyStarted(event)],
            BrainEvent::SafetyFinished(event) => vec![HostEvent::SafetyFinished(event)],
            BrainEvent::ClockReport(report) => vec![HostEvent::Clock(report)],
            BrainEvent::LiveState(state) => {
                self.live_active = state.on;
                vec![HostEvent::LiveState(state)]
            }
            BrainEvent::LiveTranscript(transcript) => vec![HostEvent::LiveTranscript(transcript)],
            BrainEvent::LiveActivity(activity) => vec![HostEvent::LiveActivity(activity)],
            BrainEvent::ConfirmRequest(request) => vec![HostEvent::Confirm {
                id: request.confirm_id,
                cmd_id: request.cmd_id,
                summary: request.summary,
                countdown_s: self.client.effective_confirm_wait(request.countdown_s),
            }],
            BrainEvent::Error(error) => vec![HostEvent::Error {
                code: error.code,
                message: error.message,
            }],
            BrainEvent::Ink(draw) => vec![
                HostEvent::Point {
                    shape: format!("{:?}", draw.shape).to_ascii_lowercase(),
                    x: draw.params.get("x").and_then(serde_json::Value::as_f64),
                    y: draw.params.get("y").and_then(serde_json::Value::as_f64),
                },
                HostEvent::Ink(draw),
            ],
            BrainEvent::SessionCreated(_) | BrainEvent::AxQuery(_) | BrainEvent::Other(_) => Vec::new(),
        }
    }

    fn drain_local(&mut self) -> Vec<HostEvent> {
        let mut events = Vec::new();
        for result in self.client.results.iter().skip(self.seen_results) {
            events.push(HostEvent::CommandResult(result.clone()));
            events.push(HostEvent::Command {
                id: result.cmd_id.clone(),
                ok: result.ok,
                error: result.error.clone(),
            });
        }
        self.seen_results = self.client.results.len();
        for line in self.client.log.iter().skip(self.seen_log) {
            events.push(HostEvent::Log(line.clone()));
        }
        self.seen_log = self.client.log.len();
        for draw in self.client.draws.drain(..) {
            events.push(HostEvent::Ink(draw));
        }
        for line in self.client.shows.drain(..) {
            events.push(HostEvent::Show(line));
        }
        for packet in self.client.playback.take() {
            events.push(HostEvent::VoicePacket(packet));
        }
        events
    }
}

fn connected(created: &SessionCreated) -> HostEvent {
    HostEvent::Connected {
        session: created.session.clone(),
        brain: created.brain.clone(),
        disclosure: disclosure::line(created, &disclosure::env_base_url),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes;
    use crate::protocol::{encode, ev};
    use crate::transport::{Incoming, mem_pair};
    use serde_json::json;

    #[test]
    fn drive_and_unbound_background_are_refused_before_a_session() {
        let (transport, _brain) = mem_pair();
        let mut drive = HostOptions::new("test", "ws://127.0.0.1:9/v1/session");
        drive.mode = Mode::Drive;
        let err = Host::connect_with(drive, transport, fakes::backends(None).0, Box::new(Vec::new))
            .err()
            .unwrap();
        assert!(err.contains("drive mode"), "{err}");

        let (transport, _brain) = mem_pair();
        let mut background = HostOptions::new("test", "ws://127.0.0.1:9/v1/session");
        background.mode = Mode::Background;
        let err = Host::connect_with(background, transport, fakes::backends(None).0, Box::new(Vec::new))
            .err()
            .unwrap();
        assert!(err.contains("name the app"), "{err}");
    }

    #[test]
    fn replay_marks_the_wire_request_and_is_refused_outside_dry_run() {
        let (transport, mut brain) = mem_pair();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(_))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            let created = json!({"session": "s_replay", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_replay"), 0.0, 1, &created))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(Some(Incoming::Text(text))) = brain.recv(Duration::from_millis(200))
                    && text.contains(ev::INPUT_TEXT_APPEND)
                {
                    return Some(text);
                }
            }
            None
        });
        let mut options = HostOptions::new("test", "ws://127.0.0.1:9/v1/session");
        options.mode = Mode::DryRun;
        let (mut host, _) =
            Host::connect_with(options, transport, fakes::backends(None).0, Box::new(Vec::new)).unwrap();
        host.submit_replay("show settings").unwrap();
        let input = brain_side.join().unwrap().expect("input.text.append");
        assert!(input.contains("\"replay\":true"), "{input}");
        assert!(input.contains("show settings"), "{input}");

        let (transport, mut brain) = mem_pair();
        std::thread::spawn(move || {
            let _ = brain.recv(Duration::from_secs(5));
            let created = json!({"session": "s_guide", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            let _ = brain.send_text(encode(ev::SESSION_CREATED, Some("s_guide"), 0.0, 1, &created));
        });
        let mut options = HostOptions::new("test", "ws://127.0.0.1:9/v1/session");
        options.mode = Mode::Guide;
        let (mut host, _) =
            Host::connect_with(options, transport, fakes::backends(None).0, Box::new(Vec::new)).unwrap();
        assert!(host.submit_replay("show settings").unwrap_err().contains("Dry-run"));
    }

    #[test]
    fn inserting_an_answer_captures_the_target_before_the_brain_types() {
        let (transport, mut brain) = mem_pair();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(_))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            let created = json!({"session": "s_insert", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_insert"), 0.0, 1, &created))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut saw_frame = false;
            while Instant::now() < deadline {
                match brain.recv(Duration::from_millis(200)) {
                    Ok(Some(Incoming::Binary(_))) => saw_frame = true,
                    Ok(Some(Incoming::Text(text))) if text.contains(ev::ANSWER_INSERT) => {
                        return (saw_frame, text);
                    }
                    Ok(Some(_)) | Ok(None) => {}
                    Err(_) => break,
                }
            }
            (saw_frame, String::new())
        });

        let options = HostOptions::new("test", "ws://127.0.0.1:9/v1/session");
        let (mut host, _) =
            Host::connect_with(options, transport, fakes::backends(None).0, Box::new(Vec::new)).unwrap();
        assert!(host.insert_answer("Meet at 3 pm.").unwrap());
        let (saw_frame, request) = brain_side.join().unwrap();
        assert!(saw_frame, "the target frame must precede the insert request");
        assert!(request.contains(ev::ANSWER_INSERT), "{request}");
        assert!(request.contains("Meet at 3 pm."), "{request}");
    }

    #[test]
    fn a_dry_run_reports_the_reply_the_step_the_confirm_and_the_end() {
        let (transport, mut brain) = mem_pair();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(_))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            let created = json!({"session": "s_1", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                .unwrap();
            // The host captures before the request. Drop the frame and its metadata.
            let mut saw_text = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && !saw_text {
                match brain.recv(Duration::from_millis(200)) {
                    Ok(Some(Incoming::Text(text))) if text.contains(ev::INPUT_TEXT_APPEND) => saw_text = true,
                    Ok(Some(_)) | Ok(None) => {}
                    Err(_) => break,
                }
            }
            assert!(saw_text, "the request never arrived");
            let say = json!({"text": "planned scroll"});
            brain.send_text(encode(ev::SAY, Some("s_1"), 1.0, 2, &say)).unwrap();
            let confirm = json!({"confirm_id": "k_1", "summary": "Delete the file", "countdown_s": 8.0});
            brain
                .send_text(encode(ev::CONFIRM_REQUEST, Some("s_1"), 1.0, 3, &confirm))
                .unwrap();
            let task = json!({"task_id": 1, "state": "done", "title": "scroll"});
            brain
                .send_text(encode(ev::TASK_UPDATED, Some("s_1"), 1.0, 4, &task))
                .unwrap();
            // The confirm reply, if the host sends one.
            let mut reply = None;
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if let Ok(Some(Incoming::Text(text))) = brain.recv(Duration::from_millis(100))
                    && text.contains(ev::CONFIRM_REPLY)
                {
                    reply = Some(text);
                    break;
                }
            }
            reply
        });

        let mut options = HostOptions::new("test", "ws://127.0.0.1:9/v1/session");
        options.ask_confirm = true;
        let (mut host, opened) =
            Host::connect_with(options, transport, fakes::backends(None).0, Box::new(Vec::new)).unwrap();
        assert!(matches!(opened.as_slice(), [HostEvent::Connected { .. }]));
        host.submit("scroll down").unwrap();

        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            events.extend(host.poll(Duration::from_millis(50)).unwrap());
            if events
                .iter()
                .any(|e| matches!(e, HostEvent::Task { state, .. } if state == "done"))
            {
                break;
            }
        }
        assert!(
            events
                .iter()
                .any(|e| matches!(e, HostEvent::Say(text) if text == "planned scroll")),
            "{events:?}"
        );
        assert!(
            events.iter().any(
                |e| matches!(e, HostEvent::Confirm { id, summary, .. } if id == "k_1" && summary == "Delete the file")
            ),
            "{events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, HostEvent::Task { state, title, .. } if state == "done" && title == "scroll")),
            "{events:?}"
        );
        host.reply_confirm("k_1", false).unwrap();
        let reply = brain_side.join().unwrap().expect("confirm reply");
        assert!(reply.contains("\"approved\":false"), "{reply}");
    }

    #[test]
    fn stop_and_a_brain_error_are_reported_and_guide_keeps_its_mode() {
        let (transport, mut brain) = mem_pair();
        std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(create))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            assert!(!create.contains("\"draw\""), "{create}");
            let created = json!({"session": "s_1", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                .unwrap();
            let error = json!({"code": "no_key", "message": "no model key"});
            brain.send_text(encode(ev::ERROR, Some("s_1"), 1.0, 2, &error)).unwrap();
            std::thread::sleep(Duration::from_secs(2));
        });
        let mut options = HostOptions::new("test", "ws://127.0.0.1:9/v1/session");
        options.mode = Mode::Guide;
        let (mut host, _) =
            Host::connect_with(options, transport, fakes::backends(None).0, Box::new(Vec::new)).unwrap();
        assert_eq!(host.mode(), Mode::Guide);
        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            events.extend(host.poll(Duration::from_millis(50)).unwrap());
            if events
                .iter()
                .any(|event| matches!(event, HostEvent::Error { code, .. } if code == "no_key"))
            {
                break;
            }
        }
        assert!(
            events.iter().any(|event| matches!(event, HostEvent::Error { code, message } if code == "no_key" && message == "no model key")),
            "{events:?}"
        );
        let stopped = host.stop().unwrap();
        assert!(
            stopped.iter().any(|event| matches!(event, HostEvent::Stopped)),
            "{stopped:?}"
        );
        assert!(host.submit("again").unwrap_err().contains("stopped"));
    }

    #[test]
    fn live_only_session_captures_screen_frames_and_stops_capturing() {
        let (transport, mut brain) = mem_pair();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(_))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            let created = json!({"session": "s_live", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_live"), 0.0, 1, &created))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut live_started = false;
            let mut live_stopped = false;
            let mut frames = 0;
            let mut frames_after_stop = 0;
            while Instant::now() < deadline && !live_stopped {
                match brain.recv(Duration::from_millis(100)) {
                    Ok(Some(Incoming::Text(text))) if text.contains(ev::LIVE_START) => live_started = true,
                    Ok(Some(Incoming::Text(text))) if text.contains(ev::LIVE_STOP) => live_stopped = true,
                    Ok(Some(Incoming::Binary(_))) if live_started && !live_stopped => frames += 1,
                    _ => {}
                }
            }
            let quiet_until = Instant::now() + Duration::from_millis(1_200);
            while Instant::now() < quiet_until {
                if let Ok(Some(Incoming::Binary(_))) = brain.recv(Duration::from_millis(100)) {
                    frames_after_stop += 1;
                }
            }
            (live_started, live_stopped, frames, frames_after_stop)
        });

        let (backends, handles) = fakes::backends(None);
        let mut options = HostOptions::new("test", "ws://127.0.0.1:9/v1/session");
        options.live = true;
        let (mut host, _) = Host::connect_with(options, transport, backends, Box::new(Vec::new)).unwrap();

        host.live_start_at(true, Some("fake:live"), 42).unwrap();
        assert_eq!(*handles.grabs.borrow(), 1, "Live must send a screen frame immediately");

        std::thread::sleep(Duration::from_millis(1_100));
        host.poll(Duration::from_millis(20)).unwrap();
        assert_eq!(*handles.grabs.borrow(), 2, "Live must keep refreshing the screen");

        host.live_stop_at(43).unwrap();
        std::thread::sleep(Duration::from_millis(1_100));
        host.poll(Duration::from_millis(20)).unwrap();
        assert_eq!(*handles.grabs.borrow(), 2, "stopped Live must not keep capturing");

        let (started, stopped, frames, frames_after_stop) = brain_side.join().unwrap();
        assert!(started && stopped, "Live start/stop did not reach the brain");
        assert!(frames >= 2, "the brain received only {frames} screen frames");
        assert_eq!(frames_after_stop, 0, "frames continued after Live stopped");
    }

    #[test]
    fn the_client_reports_the_app_in_front_and_the_keys_it_holds() {
        // The brain needs to know which app is in front (to tell that
        // `open "X"` really brought X forward) and which keys are down (so a
        // stuck modifier is visible to the safety gate).
        let (transport, mut brain) = mem_pair();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(create))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            assert!(!create.contains("\"target_app\""), "{create}");
            let created = json!({"session": "s_1", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                .unwrap();
            let mut states = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && states.len() < 1 {
                if let Ok(Some(Incoming::Text(text))) = brain.recv(Duration::from_millis(200))
                    && text.contains(ev::CLIENT_STATE)
                {
                    states.push(text);
                }
            }
            states
        });

        let (backends, handles) = fakes::backends(None);
        *handles.frontmost.borrow_mut() = Some(crate::privacy::FrontmostApp {
            binding: crate::privacy::TargetBinding {
                pid: 99,
                start_time: 5,
            },
            name: "FixtureApp".into(),
        });
        *handles.pointer.borrow_mut() = Some((120.0, 240.0));
        let (mut host, _) = Host::connect_with(
            HostOptions::new("test", "ws://127.0.0.1:9/v1/session"),
            transport,
            backends,
            Box::new(Vec::new),
        )
        .unwrap();
        host.poll(Duration::from_millis(50)).unwrap();
        let states = brain_side.join().unwrap();
        assert_eq!(states.len(), 1, "the client reported {states:?}");
        assert!(states[0].contains("\"frontmost_app\":\"FixtureApp\""), "{}", states[0]);
        assert!(states[0].contains("\"pointer\""), "{}", states[0]);
    }

    #[test]
    fn an_unchanged_machine_is_not_reported_again() {
        // As on the Mac, a report goes out only when something changed: an
        // idle session does not fill the wire.
        let (transport, mut brain) = mem_pair();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(_))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            let created = json!({"session": "s_1", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                .unwrap();
            let mut states = 0;
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if let Ok(Some(Incoming::Text(text))) = brain.recv(Duration::from_millis(200))
                    && text.contains(ev::CLIENT_STATE)
                {
                    states += 1;
                }
            }
            states
        });

        let (backends, handles) = fakes::backends(None);
        *handles.frontmost.borrow_mut() = Some(crate::privacy::FrontmostApp {
            binding: crate::privacy::TargetBinding {
                pid: 99,
                start_time: 5,
            },
            name: "FixtureApp".into(),
        });
        let (mut host, _) = Host::connect_with(
            HostOptions::new("test", "ws://127.0.0.1:9/v1/session"),
            transport,
            backends,
            Box::new(Vec::new),
        )
        .unwrap();
        for _ in 0..10 {
            host.poll(Duration::from_millis(20)).unwrap();
        }
        assert_eq!(brain_side.join().unwrap(), 1, "the client reported the same state again");
    }

    #[test]
    fn the_keys_the_agent_holds_are_reported() {
        // A stuck modifier must be visible to the brain's safety gate: it
        // decides whether `press delete` under a held ctrl is a delete.
        let (transport, mut brain) = mem_pair();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(_))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            let created = json!({"session": "s_1", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                .unwrap();
            let mut states = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && states.len() < 2 {
                if let Ok(Some(Incoming::Text(text))) = brain.recv(Duration::from_millis(200))
                    && text.contains(ev::CLIENT_STATE)
                {
                    states.push(text);
                }
            }
            states
        });

        let (backends, handles) = fakes::backends(None);
        let (mut host, _) = Host::connect_with(
            HostOptions::new("test", "ws://127.0.0.1:9/v1/session"),
            transport,
            backends,
            Box::new(Vec::new),
        )
        .unwrap();
        host.poll(Duration::from_millis(20)).unwrap();
        // The agent holds ctrl down.
        handles
            .held
            .borrow_mut()
            .apply(&crate::plan::PlannedEvent::KeyDown {
                key: "control".into(),
            });
        // A key the agent holds is what the gate must see at once: the
        // report goes out without waiting for the next half-second tick.
        host.client.publish_state(true).unwrap();
        let states = brain_side.join().unwrap();
        assert!(states.len() >= 2, "the client reported {states:?}");
        assert!(
            states.iter().any(|s| s.contains("\"held\":[\"control\"]")),
            "the held key was not reported: {states:?}"
        );
    }

    #[test]
    fn the_app_in_front_is_reported_before_the_commands_are() {
        // The brain checks, after an `open`, that the app it asked for really
        // came forward. That check reads the app in front from the report, so
        // the report must reach the brain before the results that say the
        // open ran: otherwise the brain reads the app that was in front
        // before the open and refuses to believe it.
        let (transport, mut brain) = mem_pair();
        let brain_side = std::thread::spawn(move || {
            let Ok(Some(Incoming::Text(_))) = brain.recv(Duration::from_secs(5)) else {
                panic!("no session.create");
            };
            let created = json!({"session": "s_1", "brain": "test", "provider": "fake:demo", "decider": "local", "stt": "off", "voice_local": false});
            brain
                .send_text(encode(ev::SESSION_CREATED, Some("s_1"), 0.0, 1, &created))
                .unwrap();
            // A command for the client to run.
            brain
                .send_text(encode(
                    ev::COMMANDS,
                    Some("s_1"),
                    1.0,
                    2,
                    &json!({"cmds": [{"cmd_id": "c1", "line": "say \"hi\"", "frame_seq": 1}]}),
                ))
                .unwrap();
            let mut order = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && !order.contains(&"results") {
                if let Ok(Some(Incoming::Text(text))) = brain.recv(Duration::from_millis(200)) {
                    if text.contains(ev::CLIENT_STATE) {
                        order.push("state");
                    } else if text.contains(ev::COMMAND_RESULTS) {
                        order.push("results");
                    }
                }
            }
            order
        });

        let (backends, handles) = fakes::backends(None);
        *handles.frontmost.borrow_mut() = Some(crate::privacy::FrontmostApp {
            binding: crate::privacy::TargetBinding {
                pid: 99,
                start_time: 5,
            },
            name: "Notepad".into(),
        });
        let (mut host, _) = Host::connect_with(
            HostOptions::new("test", "ws://127.0.0.1:9/v1/session"),
            transport,
            backends,
            Box::new(Vec::new),
        )
        .unwrap();
        // The client runs the command and answers.
        host.poll(Duration::from_millis(200)).unwrap();
        let order = brain_side.join().unwrap();
        assert!(
            order.iter().position(|s| *s == "state") < order.iter().position(|s| *s == "results"),
            "the order was {order:?}, the brain must hear the machine before the results"
        );
    }
}
