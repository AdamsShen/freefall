//! One client session with the brain: send frames and element tables, run the
//! brain's commands through the mode gate, answer confirmations and queries.
//!
//! Defaults are the safe ones: dry-run mode (plan, post nothing), full-screen
//! capture unless the user picks Private mode, confirmations denied by a
//! client without UI, Esc twice stops everything.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::backend::{AxAction, Backends};
use crate::lines::{self, Line};
use crate::media::{self, MediaKind};
use crate::owner;
use crate::plan::{self, Mapping};
use crate::playback::PlaybackGate;
use crate::privacy::{self, CaptureScope, FrameGuard, FrontmostApp, TargetBinding};
use crate::protocol::*;
use crate::safety::{self, ConfirmPolicy, Decision, InputArbiter, UserEvent};
use crate::transport::{Incoming, Transport};
use crate::typed::without_typed_text;

/// How often the machine is read for a `client.state` report: the Mac
/// client's timer (half a second).
const STATE_CHECK_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// `client` in session.create, e.g. "freefall-windows/0.2".
    pub client_name: String,
    pub mode: Mode,
    pub scope: CaptureScope,
    pub drive_consent: bool,
    pub confirm: ConfirmPolicy,
    /// `platform` in session.create (macos, windows, linux): the brain plans
    /// ctrl shortcuts on Windows and Linux. From the client name by default.
    pub platform: Option<String>,
    /// The token the launcher started the brain with. Set: `start` sends
    /// the owner proof and fails unless the brain proves the same token, so
    /// nothing is captured for a program that only holds the port.
    pub owner_token: Option<String>,
    /// Black out password manager windows in every frame (on by default;
    /// `--show-password-managers` turns it off).
    pub hide_password_managers: bool,
    /// Declare `draw`. Off until the overlay can show the richer lines.
    pub draw: bool,
    /// Declare `live` and `voice.out`.
    pub live: bool,
    /// Let the brain include notes for the app currently in front or targeted.
    pub app_notes: bool,
    /// Ask before ordinary risky actions. Destructive confirmations still apply.
    pub confirmations: bool,
    /// How long the app waits before denying an unanswered confirmation.
    pub confirm_countdown: f64,
    pub pointer_tolerance: safety::PointerTolerance,
}

impl ClientConfig {
    pub fn new(client_name: &str) -> Self {
        ClientConfig {
            client_name: client_name.to_string(),
            mode: Mode::DryRun,
            scope: CaptureScope::FullScreen { display: 1 },
            drive_consent: false,
            confirm: ConfirmPolicy::Deny,
            platform: platform_of(client_name).map(str::to_string),
            owner_token: None,
            hide_password_managers: true,
            draw: false,
            live: false,
            app_notes: true,
            confirmations: true,
            confirm_countdown: 3.0,
            pointer_tolerance: safety::PointerTolerance::Standard,
        }
    }
}

/// `start` with an owner token, when the brain did not prove it holds it.
pub const NOT_OURS: &str = "brain not verified: the program at the brain's address did not prove it is the brain \
     this launch started, so nothing was sent. Another program may hold the port; close Freefall and start it again";

/// The brain's close reason when it serves only the app that started it
/// (in the brain's server/__init__.py).
const OWNER_ONLY_REASON: &str = "serves only the app that started it";

/// Said instead of a bare close when another Freefall's brain holds the port.
pub const ANOTHER_FREEFALL: &str = "another Freefall is running, and its brain serves only the Freefall that started it, \
     so this run sent nothing. Close that Freefall first (on Windows, the \"Freefall brain\" window on the taskbar), \
     then start Freefall again";

fn closed(reason: Option<String>) -> String {
    match reason {
        Some(r) => format!("brain closed the session: {r}"),
        None => "brain closed the session".into(),
    }
}

/// A session refused because another Freefall started the brain gets the
/// plain words; any other error stays as it is.
fn another_freefall(error: String) -> String {
    if error.contains(OWNER_ONLY_REASON) {
        ANOTHER_FREEFALL.into()
    } else {
        error
    }
}

/// Drains the user's input since the last call (the OS monitor).
pub type UserMonitor = Box<dyn FnMut() -> Vec<UserEvent>>;

/// A key name as the planner reads it: Return or Space, under any alias.
fn submit_key(key: &str) -> Option<&'static str> {
    match key {
        "return" | "enter" | "ret" | "↩" => Some("return"),
        "space" | "spacebar" => Some("space"),
        _ => None,
    }
}

/// Lines whose keys go into the focused field: typing, Return with any
/// modifiers (Ctrl+Return can submit a form), Space with Shift at most
/// (Ctrl+Space and Win+Space are shortcuts), pressed or held.
fn into_focused_field(line: &Line) -> bool {
    match line {
        Line::Type { .. } => true,
        Line::Press { keys } => {
            keys.iter().any(|k| submit_key(k) == Some("return"))
                || (keys.iter().any(|k| submit_key(k) == Some("space"))
                    && keys.iter().all(|k| submit_key(k) == Some("space") || k == "shift"))
        }
        Line::Hold { key } => submit_key(key).is_some(),
        _ => false,
    }
}

/// Typed text that leaves the field (Tab, backtab, Escape or another control
/// character but a line break) and then types or presses more.
fn leaves_field_then_types(line: &Line) -> bool {
    let Line::Type { text } = line else {
        return false;
    };
    let breaks = ['\n', '\r'];
    match text
        .char_indices()
        .find(|(_, ch)| ch.is_control() && !breaks.contains(ch))
    {
        Some((i, ch)) => text[i + ch.len_utf8()..]
            .chars()
            .any(|c| breaks.contains(&c) || !c.is_control()),
        None => false,
    }
}

const KEEP_FRAMES: usize = 16;
const KEEP_TABLES: usize = 8;

const POINTER_REFUSAL_HINT: &str =
    "Background pointer input refused. Check that the requested point is inside the target window and unobstructed.";
const KEYBOARD_REFUSAL_HINT: &str = "Background keyboard/text input refused. Check that the target window is still open and the intended field is selected.";

struct InputRefusal {
    cmd_id: String,
    hint: &'static str,
}

/// Only attribute refusals when the plan identifies exactly one input family.
fn refusal_hint(events: &[plan::PlannedEvent]) -> Option<&'static str> {
    let (mut pointer, mut keys) = (false, false);
    for e in events {
        match e {
            plan::PlannedEvent::MouseMove { .. }
            | plan::PlannedEvent::MouseDown { .. }
            | plan::PlannedEvent::MouseUp { .. }
            | plan::PlannedEvent::Scroll { .. } => pointer = true,
            plan::PlannedEvent::KeyDown { .. }
            | plan::PlannedEvent::KeyUp { .. }
            | plan::PlannedEvent::Unicode { .. } => keys = true,
            plan::PlannedEvent::Sleep { .. } => {}
        }
    }
    match (pointer, keys) {
        (true, false) => Some(POINTER_REFUSAL_HINT),
        (false, true) => Some(KEYBOARD_REFUSAL_HINT),
        _ => None,
    }
}

pub struct Client<T: Transport> {
    pub cfg: ClientConfig,
    t: T,
    b: Backends,
    started: Instant,
    ids: u64,
    pub session: Option<String>,
    seq: u32,
    frames: VecDeque<(u32, Mapping)>,
    guard: FrameGuard,
    tables: VecDeque<(String, Vec<AxElement>)>,
    last_table: Option<(Vec<AxElement>, [u32; 2])>,
    table_serial: u32,
    arbiter: InputArbiter,
    /// Commands not finished yet, the running one first.
    queue: VecDeque<WireCommand>,
    /// When the `wait` at the front of the queue is over.
    wake: Option<Instant>,
    /// Results not sent yet.
    finished: Vec<CommandResult>,
    stopped: bool,
    /// Thinking or Working: the brain is still on a task, so user input takes over
    /// even between commands. Listening or Paused clears it.
    task_active: bool,
    /// The OS user-input monitor (low-level hooks on Windows), polled between
    /// brain messages and before every command, so takeover and Esc twice
    /// fire while a batch runs.
    monitor: Option<UserMonitor>,
    /// The last pixel click this client posted, with the frame it was in:
    /// a password field under it has focus for the `type` after it.
    clicked: Option<((i64, i64), Mapping)>,
    /// The last element line acted on a password field (`focus #N`,
    /// `press #N`, a confirmed `type #N`).
    secure_focus: bool,
    /// Local-only notes (never sent to the brain or a model).
    pub log: Vec<String>,
    pub said: Vec<String>,
    pub labels: Vec<String>,
    pub results: Vec<CommandResult>,
    /// Draw and point lines the overlay has not taken yet.
    pub shows: Vec<String>,
    /// The drawings a show line asked for, as the overlay's own draw
    /// actions. The numbered step badges travel this way, so the app can
    /// build the teaching lesson from them.
    pub draws: Vec<freefall_protocol::InkDraw>,
    /// Bounded, ordered agent speech, PCM16 24 kHz mono, not yet played.
    pub playback: PlaybackGate,
    /// Local Windows diagnostics, kept separate from the session log and wire results.
    refusals: Vec<InputRefusal>,
    /// A confirm the app has not answered. Only `ConfirmPolicy::Ask` holds one.
    pending_confirm: Option<ConfirmRequest>,
    pending_confirm_deadline: Option<Instant>,
    /// The last `client.state` that was sent, coarse pointer included. A new
    /// report goes out only when something changed, as on the Mac, so an idle
    /// session does not fill the wire.
    last_state: Option<ClientState>,
    /// The `cmd_id` of the last command this client finished. The focus
    /// report names it, so the brain can tell a stale focus read from a
    /// current one (as the Mac client does).
    last_ran_cmd: Option<String>,
    /// When the machine is read again for a `client.state`.
    next_state_check: Instant,
}

impl<T: Transport> Client<T> {
    pub fn new(cfg: ClientConfig, t: T, b: Backends) -> Self {
        let guard = FrameGuard::new(&cfg.scope);
        Client {
            cfg,
            t,
            b,
            started: Instant::now(),
            ids: 0,
            session: None,
            seq: 0,
            frames: VecDeque::new(),
            guard,
            tables: VecDeque::new(),
            last_table: None,
            table_serial: 0,
            arbiter: InputArbiter::new(),
            queue: VecDeque::new(),
            wake: None,
            finished: Vec::new(),
            stopped: false,
            task_active: false,
            monitor: None,
            clicked: None,
            secure_focus: false,
            log: Vec::new(),
            said: Vec::new(),
            labels: Vec::new(),
            results: Vec::new(),
            refusals: Vec::new(),
            pending_confirm: None,
            pending_confirm_deadline: None,
            last_state: None,
            last_ran_cmd: None,
            next_state_check: Instant::now(),
            shows: Vec::new(),
            draws: Vec::new(),
            playback: PlaybackGate::default(),
        }
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    fn send(&mut self, kind: &str, data: &impl Serialize) -> Result<(), String> {
        self.ids += 1;
        let text = encode(kind, self.session.as_deref(), self.now(), self.ids, data);
        self.t.send_text(text)
    }

    fn binding(&self) -> Option<TargetBinding> {
        self.cfg.scope.binding()
    }

    /// Send `session.create` and wait for `session.created`.
    pub fn start(&mut self, timeout: Duration) -> Result<SessionCreated, String> {
        let mut modes = vec![Mode::DryRun];
        if self.cfg.mode != Mode::DryRun {
            modes.push(self.cfg.mode);
        }
        let target_app = match &self.cfg.scope {
            CaptureScope::Private { name, .. } => Some(name.clone()),
            CaptureScope::FullScreen { .. } => None,
        };
        let mut capabilities = vec![CAPABILITIES[0].to_string()];
        if target_app.is_some() {
            capabilities.push(CAPABILITIES[1].to_string()); // element tables need a bound target
        }
        if self.cfg.draw {
            capabilities.push("draw".into());
        }
        if self.cfg.live {
            capabilities.push("live".into());
            capabilities.push("voice.out".into());
        }
        // The brain uses the first display until the frame metadata arrives.
        let mut displays = self.b.capture.displays();
        if self.cfg.platform.as_deref() == Some("windows")
            && let CaptureScope::Private { display, .. } = self.cfg.scope
            && let Some(index) = displays.iter().position(|d| d.id == display)
        {
            displays[..=index].rotate_right(1);
        }
        let mut create = SessionCreate {
            client: self.cfg.client_name.clone(),
            displays,
            modes,
            mode: self.cfg.mode,
            input_backend: if self.cfg.mode.posts_nothing() {
                "dry-run".into()
            } else {
                self.b.input.name().into()
            },
            target_app,
            capabilities,
            drive_consent: (self.cfg.mode == Mode::Drive).then_some(self.cfg.drive_consent),
            platform: self.cfg.platform.clone(),
            app_notes: Some(self.cfg.app_notes),
            confirmations: Some(self.cfg.confirmations),
            owner_nonce: None,
            owner_proof: None,
        };
        let mut expected = None;
        if let Some(token) = &self.cfg.owner_token {
            let nonce = owner::random_hex()?;
            create.owner_proof = Some(owner::proof(token, owner::Role::App, &nonce));
            expected = Some(owner::proof(token, owner::Role::Brain, &nonce));
            create.owner_nonce = Some(nonce);
        }
        self.send(ev::SESSION_CREATE, &create)?;
        let deadline = Instant::now() + timeout;
        let Some(expected) = expected else {
            while Instant::now() < deadline {
                let event = self.pump(deadline - Instant::now()).map_err(another_freefall)?;
                if let Some(BrainEvent::SessionCreated(c)) = event {
                    return Ok(c);
                }
            }
            return Err("no session.created from the brain".into());
        };
        // Until the brain proves the token, nothing it sends is acted on:
        // only session.created is read and every other event is dropped (no
        // command runs, no element table or confirmation reply goes out), as
        // in the Mac app. A brain started with a token closes a session that
        // does not prove it; one that does not answer is no more ours.
        while Instant::now() < deadline {
            let text = match self.t.recv(deadline - Instant::now()) {
                Ok(None) | Ok(Some(Incoming::Binary(_))) => continue,
                Ok(Some(Incoming::Text(t))) => t,
                Ok(Some(Incoming::Closed)) => {
                    let why = closed(self.t.close_reason());
                    return Err(another_freefall(format!("{NOT_OURS} ({why})")));
                }
                Err(e) => return Err(format!("{NOT_OURS} ({e})")),
            };
            let Ok(BrainEvent::SessionCreated(c)) = BrainEvent::parse(&text) else {
                continue;
            };
            if !c.owner_proof.as_deref().is_some_and(|p| owner::matches(p, &expected)) {
                return Err(NOT_OURS.into());
            }
            self.handle(&BrainEvent::SessionCreated(c.clone()))?;
            return Ok(c);
        }
        Err(format!("{NOT_OURS} (no session.created from the brain)"))
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send(ev::INPUT_TEXT_APPEND, &json!({ "text": text }))
    }

    /// Ask the brain to type an answer into the focused field. The brain runs
    /// it through the same safety gate, mode, consent and confirmation path as
    /// other input commands. False means there is nothing safe to type.
    pub fn insert_answer(&mut self, text: &str) -> Result<bool, String> {
        let Some(text) = crate::answer::for_insert(text) else {
            return Ok(false);
        };
        self.send(ev::ANSWER_INSERT, &json!({ "text": text }))?;
        Ok(true)
    }

    /// Replace the planner's short local-memory context. An empty string clears it.
    pub fn set_memory(&mut self, text: &str) -> Result<(), String> {
        self.send(ev::MEMORY_SET, &json!({ "text": text }))
    }

    /// A saved-history dry-run replay. The explicit flag keeps the brain from
    /// turning it into a Memory entry or routine.
    pub fn send_replay(&mut self, text: &str) -> Result<(), String> {
        self.send(ev::INPUT_TEXT_APPEND, &json!({ "text": text, "replay": true }))
    }

    /// One push-to-talk or Live chunk. PCM16, 24 kHz, mono.
    pub fn send_audio(&mut self, pcm: &[u8]) -> Result<(), String> {
        self.ids += 1;
        let frame = media::encode(MediaKind::AudioIn, self.now(), self.ids as u32, pcm);
        self.t.send_binary(frame)
    }

    /// End the utterance. The pointer is where a spoken click lands.
    pub fn end_audio(&mut self, x: f64, y: f64) -> Result<(), String> {
        self.send(ev::INPUT_AUDIO_END, &json!({ "pointer": { "x": x, "y": y } }))
    }

    pub fn live_start(&mut self, speak: bool) -> Result<(), String> {
        self.live_start_with(speak, None)
    }

    pub fn live_start_with(&mut self, speak: bool, provider: Option<&str>) -> Result<(), String> {
        self.playback.begin_stream();
        self.send_live_start(speak, provider)
    }

    pub fn live_start_at(&mut self, speak: bool, provider: Option<&str>, generation: u64) -> Result<(), String> {
        self.playback.set_generation(generation);
        self.send_live_start(speak, provider)
    }

    fn send_live_start(&mut self, speak: bool, provider: Option<&str>) -> Result<(), String> {
        let mut data = json!({ "speak": speak });
        if let Some(provider) = provider {
            data["provider"] = json!(provider);
        }
        self.send(ev::LIVE_START, &data)
    }

    pub fn live_stop(&mut self) -> Result<(), String> {
        self.playback.invalidate();
        self.send(ev::LIVE_STOP, &json!({}))
    }

    pub fn live_stop_at(&mut self, generation: u64) -> Result<(), String> {
        self.playback.set_generation(generation);
        self.send(ev::LIVE_STOP, &json!({}))
    }

    /// Report a local overlay action back to the brain. This is feedback only:
    /// it never confirms a command or acts as user takeover.
    pub fn draw_event(&mut self, kind: &str, ids: &[String], by: &str) -> Result<(), String> {
        self.send(ev::DRAW_EVENT, &json!({ "kind": kind, "ids": ids, "by": by }))
    }

    /// Capture and send one frame if the scope allows it, then the target's
    /// element table (Private mode). Returns whether a frame was sent.
    pub fn capture_once(&mut self) -> Result<bool, String> {
        if self.stopped || self.guard.tripped().is_some() {
            return Ok(false);
        }
        // Live layout first (#748): bounds, windows and input must agree
        // with the OS right now, not with startup coordinates.
        self.b.capture.refresh();
        let display = self.cfg.scope.display();
        let bounds = self.b.capture.display_bounds(display).ok_or("unknown display")?;
        let windows = self.b.capture.windows();
        let mut plan = match privacy::plan_capture(&self.cfg.scope, bounds, &windows) {
            Ok(p) => p,
            Err(why) => {
                self.log.push(format!("no frame: {why:?}"));
                return Ok(false);
            }
        };
        if self.cfg.hide_password_managers {
            // Read before the grab; the backend reads again after it (CapturePlan::hidden_after_grab).
            plan.hide = privacy::hidden_rects(&self.b.capture.password_manager_windows(), plan.region);
            plan.hide_password_managers = true;
        }
        match self.b.capture.password_field_rects() {
            Ok(fields) => plan.hide.extend(privacy::hidden_rects(&fields, plan.region)),
            Err(why) => {
                self.log.push(format!("frame held: {why}"));
                return Ok(false);
            }
        }
        // Commands run in this same loop, so every input acknowledged so far
        // was posted before this instant and none during the grab.
        let captured = self.now();
        let frame = self.b.capture.grab(display, &plan)?;
        if !self.guard.allow(frame.owner, self.b.probe.as_ref()) {
            self.log
                .push(format!("capture stopped: {}", self.guard.tripped().unwrap_or("guard")));
            return Ok(false);
        }
        self.seq += 1;
        let seq = self.seq;
        let size = [frame.width, frame.height];
        self.t
            .send_binary(media::encode(MediaKind::ScreenFrame, self.now(), seq, &frame.jpeg))?;
        let private = plan.keep.is_some();
        let meta = FrameMeta {
            seq,
            width: frame.width,
            height: frame.height,
            display,
            scale: frame.width as f64 / plan.region[2],
            changed_rect: None,
            region: private.then_some(plan.region),
            windows: plan.windows,
            captured: Some(captured),
        };
        self.send(ev::FRAME_META, &meta)?;
        self.frames.push_back((
            seq,
            Mapping {
                region: plan.region,
                frame: size,
            },
        ));
        while self.frames.len() > KEEP_FRAMES {
            self.frames.pop_front();
        }
        if let Some(target) = self.binding() {
            self.send_table(target, seq, plan.region, size)?;
        }
        Ok(true)
    }

    pub fn invalidate_capture(&mut self) {
        self.b.capture.invalidate();
    }

    fn send_table(&mut self, target: TargetBinding, seq: u32, region: [f64; 4], size: [u32; 2]) -> Result<(), String> {
        let tree = self.b.ax.tree(target, region, size)?;
        let (elements, truncated) = privacy::element_table(&tree, target, size);
        if self.last_table.as_ref() == Some(&(elements.clone(), size))
            && let Some((table, _)) = self.tables.back()
        {
            let table = table.clone();
            return self.send(
                ev::AX_ELEMENTS,
                &AxElements {
                    table,
                    frame_seq: seq,
                    frame: size,
                    elements: None,
                    truncated: None,
                    unchanged: Some(true),
                },
            );
        }
        self.table_serial += 1;
        let table = format!("t{}", self.table_serial);
        self.tables.push_back((table.clone(), elements.clone()));
        while self.tables.len() > KEEP_TABLES {
            self.tables.pop_front();
        }
        self.last_table = Some((elements.clone(), size));
        self.send(
            ev::AX_ELEMENTS,
            &AxElements {
                table,
                frame_seq: seq,
                frame: size,
                elements: Some(elements),
                truncated: truncated.then_some(true),
                unchanged: None,
            },
        )
    }

    /// Receive and handle at most one message, and carry on after a `wait`
    /// that is over. Returns early when a `wait` ends before `timeout`.
    pub fn pump(&mut self, timeout: Duration) -> Result<Option<BrainEvent>, String> {
        let left = |t: Instant| t.saturating_duration_since(Instant::now());
        if self
            .pending_confirm_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.deny_pending_confirmation("confirmation timed out")?;
        }
        let timeout = self.wake.map_or(timeout, |t| timeout.min(left(t)));
        let timeout = self
            .pending_confirm_deadline
            .map_or(timeout, |deadline| timeout.min(left(deadline)));
        let text = match self.t.recv(timeout)? {
            // Only when nothing has arrived: a stop already sent comes first.
            None => {
                if self
                    .pending_confirm_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
                {
                    self.deny_pending_confirmation("confirmation timed out")?;
                }
                return self.run_queue().map(|_| None);
            }
            Some(Incoming::Binary(frame)) => {
                if let Ok((MediaKind::VoiceOut, _, media_seq, pcm)) = media::decode(&frame) {
                    let _ = self.playback.push_current(media_seq, pcm);
                }
                return Ok(None);
            }
            Some(Incoming::Closed) => return Err(closed(self.t.close_reason())),
            Some(Incoming::Text(t)) => t,
        };
        let event = BrainEvent::parse(&text)?;
        self.handle(&event)?;
        Ok(Some(event))
    }

    fn handle(&mut self, event: &BrainEvent) -> Result<(), String> {
        match event {
            BrainEvent::SessionCreated(c) => self.session = Some(c.session.clone()),
            BrainEvent::Label(l) => {
                self.task_active = matches!(l.label.as_str(), "Thinking" | "Working");
                if matches!(l.label.as_str(), "Paused" | "Listening") {
                    // The task ended. As on macOS, what is left never runs and
                    // nothing stays held; the brain forgets its holds here too.
                    self.queue.clear();
                    self.wake = None;
                    self.release_input();
                }
                self.labels.push(l.label.clone());
            }
            BrainEvent::Say(s) => self.said.push(s.text.clone()),
            BrainEvent::Error(e) => self
                .log
                .push(without_typed_text(&format!("brain error {}: {}", e.code, e.message))),
            BrainEvent::Commands(c) => {
                self.queue.extend(c.cmds.iter().cloned());
                self.run_queue()?;
            }
            BrainEvent::ConfirmRequest(r) => {
                if self.cfg.confirm == ConfirmPolicy::Ask && !self.stopped && self.pending_confirm.is_none() {
                    self.log
                        .push(without_typed_text(&format!("confirm pending: {}", r.summary)));
                    self.pending_confirm = Some(r.clone());
                    self.pending_confirm_deadline =
                        Some(Instant::now() + Duration::from_secs_f64(self.effective_confirm_wait(r.countdown_s)));
                } else {
                    let approved = self.cfg.confirm == ConfirmPolicy::Approve && !self.stopped;
                    // The summary is the line asked about: a typed value prints as its length.
                    self.log
                        .push(without_typed_text(&format!("confirm {:?}: {}", approved, r.summary)));
                    self.send(
                        ev::CONFIRM_REPLY,
                        &ConfirmReply {
                            confirm_id: r.confirm_id.clone(),
                            approved,
                        },
                    )?;
                }
            }
            BrainEvent::AxQuery(q) => {
                // Only the bound target's elements; without one, nothing (no other app is read).
                let (elements, frame) = match (self.binding(), self.frames.back().map(|(_, m)| *m)) {
                    (Some(target), Some(m)) => {
                        let tree = self.b.ax.tree(target, m.region, m.frame)?;
                        (privacy::element_table(&tree, target, m.frame).0, Some(m.frame))
                    }
                    _ => (Vec::new(), None),
                };
                let app = match &self.cfg.scope {
                    CaptureScope::Private { name, .. } => Some(name.clone()),
                    CaptureScope::FullScreen { .. } => None,
                };
                self.send(
                    ev::AX_RESULT,
                    &AxResult {
                        query_id: q.query_id.clone(),
                        app,
                        elements,
                        frame,
                    },
                )?;
            }
            BrainEvent::SafetyStarted(_)
            | BrainEvent::SafetyFinished(_)
            | BrainEvent::ClockReport(_)
            | BrainEvent::LiveTranscript(_)
            | BrainEvent::TaskUpdated(_)
            | BrainEvent::Ink(_)
            | BrainEvent::Other(_) => {}
            BrainEvent::LiveState(state) if !state.on => {
                self.playback.invalidate();
            }
            BrainEvent::LiveActivity(activity) if activity.interrupted == Some(true) => {
                self.playback.invalidate();
            }
            BrainEvent::LiveState(_) | BrainEvent::LiveActivity(_) => {}
        }
        Ok(())
    }

    /// The confirm the app still has to answer, if any.
    pub fn pending_confirm(&self) -> Option<&ConfirmRequest> {
        self.pending_confirm.as_ref()
    }

    /// The shorter of the brain's requested wait and this client's limit.
    pub fn effective_confirm_wait(&self, requested: f64) -> f64 {
        let limit = if self.cfg.confirm_countdown.is_finite() && self.cfg.confirm_countdown > 0.0 {
            self.cfg.confirm_countdown.clamp(1.0, 10.0)
        } else {
            10.0
        };
        let asked = if requested.is_finite() && requested > 0.0 {
            requested
        } else {
            limit
        };
        asked.min(limit)
    }

    /// Apply a new answer cap to the active session without reopening it.
    pub fn set_confirm_countdown(&mut self, seconds: f64) {
        self.cfg.confirm_countdown = if seconds.is_finite() {
            seconds.clamp(1.0, 10.0)
        } else {
            3.0
        };
    }

    /// Answer the held confirm. A different id, or none held, is an error and sends nothing.
    pub fn reply_confirm(&mut self, confirm_id: &str, approved: bool) -> Result<(), String> {
        let Some(pending) = self.pending_confirm.as_ref() else {
            return Err("no confirmation is waiting".into());
        };
        if pending.confirm_id != confirm_id {
            return Err("that confirmation is not the one waiting".into());
        }
        let pending = self.pending_confirm.take().expect("checked");
        self.pending_confirm_deadline = None;
        let approved = approved && !self.stopped;
        self.log.push(without_typed_text(&format!(
            "confirm {:?}: {}",
            approved, pending.summary
        )));
        self.send(
            ev::CONFIRM_REPLY,
            &ConfirmReply {
                confirm_id: pending.confirm_id,
                approved,
            },
        )
    }

    fn deny_pending_confirmation(&mut self, reason: &str) -> Result<(), String> {
        let Some(pending) = self.pending_confirm.take() else {
            self.pending_confirm_deadline = None;
            return Ok(());
        };
        self.pending_confirm_deadline = None;
        self.log
            .push(without_typed_text(&format!("{reason}; denied: {}", pending.summary)));
        self.send(
            ev::CONFIRM_REPLY,
            &ConfirmReply {
                confirm_id: pending.confirm_id,
                approved: false,
            },
        )
    }

    /// Run queued commands up to a `wait` that is not over, and send their
    /// results. It never sleeps: frames, queries and stop go on meanwhile.
    fn run_queue(&mut self) -> Result<(), String> {
        while let Some(c) = self.queue.front().cloned() {
            // The user moves first: a takeover or Esc twice since the last
            // command NACKs the rest, which then never run.
            if self.poll_user()? != Decision::Ignore {
                break;
            }
            if let Ok(Line::Wait { ms }) = lines::parse(&c.line)
                && !self.stopped
            {
                let now = Instant::now();
                if now < *self.wake.get_or_insert(now + Duration::from_millis(ms)) {
                    break;
                }
                self.wake = None;
            }
            let result = self.execute(&c);
            // The brain checks which command had run when the client read
            // the focus (as on the Mac): a focus report that names an older
            // command than the last focus-moving line is stale.
            self.last_ran_cmd = Some(c.cmd_id.clone());
            self.finished.push(result);
            self.queue.pop_front();
        }
        self.send_results()
    }

    fn send_results(&mut self) -> Result<(), String> {
        if self.finished.is_empty() {
            return Ok(());
        }
        let results = std::mem::take(&mut self.finished);
        self.results.extend(results.iter().cloned());
        // The commands are done: the app in front may have changed (an
        // `open` brings one forward). The brain is told before it hears the
        // results, so its check that the app it asked for really came
        // forward reads a current report and not the one from before.
        let state_error = self.publish_state(true).err();
        self.send(ev::COMMAND_RESULTS, &CommandResults { results })?;
        // The results are the answer the brain waits for: they go out even
        // when the report before them failed.
        match state_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn execute(&mut self, c: &WireCommand) -> CommandResult {
        let outcome = self.run(c);
        let at = self.now();
        match outcome {
            Ok(observed) => CommandResult {
                cmd_id: c.cmd_id.clone(),
                ok: true,
                at,
                error: None,
                observed: Some(observed),
            },
            Err(error) => CommandResult {
                cmd_id: c.cmd_id.clone(),
                ok: false,
                at,
                error: Some(error),
                observed: None,
            },
        }
    }

    fn run(&mut self, c: &WireCommand) -> Result<Value, String> {
        if self.stopped {
            return Err("bad_command: stopped by the user".into());
        }
        let line = lines::parse(&c.line).map_err(|e| format!("bad_command: {e}"))?;
        if let lines::Line::Show { line } = &line {
            // A drawing the overlay can show becomes a draw action, so the
            // numbered step badges reach the teaching lesson.
            if let Some(draw) = lines::show_draw(line) {
                self.draws.push(draw);
            } else {
                self.shows.push(line.clone());
            }
            return Ok(json!({ "via": "overlay" }));
        }
        if !line.posts_input() {
            return Ok(json!({ "via": "noop" }));
        }
        let target = self.binding();
        safety::check_mode(self.cfg.mode, c.mode, self.cfg.drive_consent, target.is_some())?;
        if line.is_element() {
            return self.run_element(c, &line);
        }
        if matches!(&line, Line::Release { key } if key == "all") {
            if self.cfg.mode == Mode::DryRun {
                return Ok(json!({ "via": "dry-run", "planned": ["release all"] }));
            }
            // The brain's own `release all` ends a drag where the pointer is.
            let released = self.release(false);
            return Ok(json!({ "via": "hid-events", "released": released }));
        }
        if let Line::Open { target } = &line {
            return self.open(target);
        }
        if let Line::CopyRegion { .. } = &line {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let image = c.image.as_ref().ok_or("bad_command: copy came without a picture")?;
            if image.png.is_empty() || image.png.len() > 16 * 1024 * 1024 {
                return Err("bad_command: copy came without a picture".into());
            }
            // The brain states the size of the crop it cut. A picture that
            // claims a size no clipboard should hold is refused before it is
            // decoded, so a lying `width`/`height` cannot make the client
            // allocate an enormous bitmap.
            if let Some(dimensions) = image.width.zip(image.height)
                && (dimensions.0 == 0 || dimensions.1 == 0 || dimensions.0 > 8192 || dimensions.1 > 8192)
            {
                return Err("bad_command: copy came without a picture".into());
            }
            let png = STANDARD.decode(&image.png).map_err(|_| "bad_command: copy came without a picture")?;
            if png.len() > 12 * 1024 * 1024 || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err("bad_command: copy came without a picture".into());
            }
            if self.cfg.mode == Mode::DryRun {
                return Ok(json!({ "via": "dry-run", "planned": ["copy"], "copied": "picture" }));
            }
            return self.b.input.copy_picture(&png).map(|via| json!({ "via": via, "copied": "picture" }));
        }
        let seq = c.frame_seq.or(c.seq).ok_or("no_frame_mapping")?;
        let mapping = self
            .frames
            .iter()
            .find(|(s, _)| *s == seq)
            .map(|(_, m)| *m)
            .ok_or("no_frame_mapping")?;
        let events = plan::plan(&line, &mapping)?;
        if self.cfg.mode == Mode::DryRun {
            let planned: Vec<String> = events.iter().map(ToString::to_string).collect();
            return Ok(json!({ "via": "dry-run", "planned": planned }));
        }
        // Fail closed: typing into a password field needs the user's yes on
        // this very line, whatever the brain could name. Nothing is typed;
        // the brain asks and sends the line again with `confirmed`.
        // Return submits the field and Space presses what has focus, so they
        // need the yes too; text that leaves the field with Tab and goes on
        // lands in a field this read never saw, so it needs one whatever the
        // focus (found in review).
        if c.confirmed != Some(true)
            && (leaves_field_then_types(&line) || (into_focused_field(&line) && self.types_into_secure()))
        {
            return Err(privacy::SECURE_FIELD.into());
        }
        let via = self.post(&c.cmd_id, &events, target)?;
        match line {
            Line::Click { x, y, .. } | Line::Double { x, y } => {
                self.clicked = Some(((x, y), mapping));
                self.secure_focus = false;
            }
            _ => {}
        }
        Ok(json!({ "via": via }))
    }

    fn post(
        &mut self,
        cmd_id: &str,
        events: &[plan::PlannedEvent],
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        self.b.input.post(events, self.cfg.mode, target).inspect_err(|e| {
            // Part of the events may have gone out: let go of anything
            // the agent still holds before reporting the failure.
            let released = self.release_input();
            if !released.is_empty() {
                self.log.push(format!("released after a failed post: {released:?}"));
            }
            if self.cfg.platform.as_deref() == Some("windows")
                && self.cfg.mode == Mode::Background
                && e == "off_target_window"
                && let Some(hint) = refusal_hint(events)
            {
                self.refusals.push(InputRefusal {
                    cmd_id: cmd_id.to_string(),
                    hint,
                });
            }
        })
    }

    /// Whether keys would land in a password field: the last element line
    /// focused one, it has keyboard focus, or the last click landed in one.
    /// Reads roles, frames and focus only (no value).
    /// Fails closed: a read that fails (a timeout, a dead bus) or no frame
    /// to read it for counts as a password field.
    ///
    /// With a bound target (Background and Private) the target's own tree
    /// answers. Drive mode has no target: it asks the app in front, the way
    /// the Mac client does. Without an answer it still fails closed.
    fn types_into_secure(&mut self) -> bool {
        if self.secure_focus {
            return true;
        }
        let Some(target) = self.binding() else {
            return self.b.ax.focused_secure().unwrap_or(true);
        };
        let (clicked, m) = match self.clicked {
            Some((p, m)) => (Some(p), m),
            None => match self.frames.back() {
                Some((_, m)) => (None, *m),
                None => return true,
            },
        };
        match self.b.ax.tree(target, m.region, m.frame) {
            Ok(tree) => privacy::types_into_secure(&tree, target, clicked),
            Err(e) => {
                self.log
                    .push(format!("focus read failed, counted as a password field: {e}"));
                true
            }
        }
    }

    /// Let go of every key and button the agent holds (drive mode), as a stop
    /// does: a held mouse button goes back to where it went down first.
    /// Returns the names released; a failure is logged, never fatal.
    pub fn release_input(&mut self) -> Vec<String> {
        self.release(true)
    }

    fn release(&mut self, back: bool) -> Vec<String> {
        if self.cfg.mode.posts_nothing() {
            return Vec::new();
        }
        let res = if back {
            self.b.input.let_go()
        } else {
            self.b.input.release_all()
        };
        match res {
            Ok(names) => names,
            Err(e) => {
                self.log.push(format!("release failed: {e}"));
                Vec::new()
            }
        }
    }

    /// The OS user-input monitor, polled between brain messages and before
    /// every command.
    pub fn set_user_monitor(&mut self, monitor: UserMonitor) {
        self.monitor = Some(monitor);
    }

    pub fn set_pointer_tolerance(&mut self, tolerance: safety::PointerTolerance) {
        self.cfg.pointer_tolerance = tolerance;
        let effective = if self.cfg.mode == Mode::Background { safety::PointerTolerance::Standard } else { tolerance };
        self.arbiter.set_pointer_tolerance(effective);
    }

    /// Feed everything the user did since the last poll to the session.
    /// Returns the strongest decision (KillAll over Interrupt over Ignore).
    pub fn poll_user(&mut self) -> Result<Decision, String> {
        let events = match self.monitor.as_mut() {
            Some(m) => m(),
            None => return Ok(Decision::Ignore),
        };
        let mut strongest = Decision::Ignore;
        for e in events {
            match self.on_user_event(e)? {
                Decision::KillAll => strongest = Decision::KillAll,
                Decision::Interrupt if strongest == Decision::Ignore => strongest = Decision::Interrupt,
                _ => {}
            }
        }
        Ok(strongest)
    }

    /// `open "name"`: no input events. A session with a target app opens only
    /// that app (`Notepad` is `notepad.exe`). Dry-run plans it; the clients
    /// have no launcher yet, so acting says so instead of acknowledging it.
    fn open(&mut self, name: &str) -> Result<Value, String> {
        let app = |s: &str| s.trim().to_lowercase().trim_end_matches(".exe").to_string();
        if let CaptureScope::Private { name: target, .. } = &self.cfg.scope
            && app(name) != app(target)
        {
            return Err("off_target_app".into());
        }
        if self.cfg.mode == Mode::DryRun {
            return Ok(json!({ "via": "dry-run", "planned": ["open"] }));
        }
        let opened = self.b.input.open_detailed(name, self.cfg.mode)?;
        let mut observed = json!({ "via": opened.via });
        if let Some(kind) = opened.kind {
            observed["open"] = json!(kind);
        }
        if let Some(app) = opened.app_name {
            observed["opened_app"] = json!(app);
        }
        Ok(observed)
    }

    fn run_element(&mut self, c: &WireCommand, line: &Line) -> Result<Value, String> {
        let target = self.binding().ok_or("no_target_app")?;
        let r = c.element.as_ref().ok_or("bad_command: element line without a table")?;
        let n = match line {
            Line::PressElement { n } | Line::TypeElement { n, .. } | Line::FocusElement { n } => *n,
            _ => unreachable!(),
        };
        if n != r.n {
            return Err("bad_command: element id differs from the table reference".into());
        }
        let (_, table) = self.tables.iter().find(|(t, _)| *t == r.table).ok_or("stale_target")?;
        let el = table.iter().find(|e| e.n == Some(n)).cloned().ok_or("stale_target")?;
        // Re-read: the element must still be there with the same role, name and frame.
        let m = self.frames.back().map(|(_, m)| *m).ok_or("no_frame_mapping")?;
        let tree = self.b.ax.tree(target, m.region, m.frame)?;
        let (now, _) = privacy::element_table(&tree, target, m.frame);
        let same = |e: &AxElement| {
            e.role == el.role
                && (
                    e.title.as_ref(),
                    e.label.as_ref(),
                    e.placeholder.as_ref(),
                    e.id.as_ref(),
                ) == (
                    el.title.as_ref(),
                    el.label.as_ref(),
                    el.placeholder.as_ref(),
                    el.id.as_ref(),
                )
                && (e.x - el.x).abs() <= 1
                && (e.y - el.y).abs() <= 1
                && (e.w - el.w).abs() <= 1
                && (e.h - el.h).abs() <= 1
        };
        let current = now.into_iter().find(same).ok_or("stale_target")?;
        let action = match line {
            Line::PressElement { .. } => AxAction::Press,
            Line::FocusElement { .. } => AxAction::Focus,
            Line::TypeElement { text, .. } => AxAction::Insert(text.clone()),
            _ => unreachable!(),
        };
        if current.enabled == Some(false) && action != AxAction::Focus {
            return Err("element_disabled".into());
        }
        // Background mode must not steal foreground focus (#747): a Focus
        // action (or Press on a text field, which focuses) is refused
        // recoverably so the planner can use coordinates or ask for Drive.
        // Dry-run above already planned it without posting anything.
        // A password row: every element line on it would focus it (`type #N`
        // focuses it before the keys), so in Background it is refused here,
        // before the `secure_field` check, whether or not the line carries the
        // yes: the user is never asked for a line that cannot run.
        let secure_row = current.role == privacy::SECURE_ROLE;
        if self.cfg.mode == Mode::Background && secure_row {
            return Err(privacy::SECURE_BACKGROUND_FOCUS.into());
        }
        if self.cfg.mode == Mode::Background
            && (matches!(action, AxAction::Focus)
                || (matches!(action, AxAction::Press)
                    && matches!(current.role.as_str(), "field" | "combobox" | "document")))
        {
            return Err(
                "background_focus: focusing would steal the foreground in Background mode; use coordinates or Drive mode"
                    .into(),
            );
        }
        let read_back = json!({ "role": current.role, "title": current.title, "label": current.label });
        if self.cfg.mode == Mode::DryRun {
            let verb = match action {
                AxAction::Press => "press",
                AxAction::Focus => "focus",
                AxAction::Insert(_) => "insert",
            };
            return Ok(json!({ "via": "dry-run", "planned": [format!("ax {verb} #{n}")], "element": read_back }));
        }
        // Focus moves to this element (or stays where it was if acting fails).
        self.clicked = None;
        let secure = current.role == privacy::SECURE_ROLE;
        if secure && let AxAction::Insert(text) = &action {
            // Never typed into without the user's yes on this line. With it:
            // AX focus, then the keys (a password field's value is never read
            // or set through accessibility).
            if c.confirmed != Some(true) {
                return Err(privacy::SECURE_FIELD.into());
            }
            self.b.ax.act(target, &current, &AxAction::Focus)?;
            self.secure_focus = true;
            let events = plan::plan(&Line::Type { text: text.clone() }, &m)?;
            let via = self.post(&c.cmd_id, &events, Some(target))?;
            return Ok(json!({ "via": via, "element": read_back }));
        }
        let via = match self.b.ax.act(target, &current, &action) {
            Ok(via) => via,
            Err(error) => {
                // Fast-path AX approval never authorizes a click or keystrokes.
                // The brain recognizes this exact result and checks the line again.
                let recoverable = matches!(error.as_str(), "ax_action_unavailable" | "ax_action_failed" | "ax_focus_failed");
                if c.ax_only == Some(true) && recoverable {
                    return Err("ax_focus_failed".into());
                }
                // Permission/identity/secure refusals must not become pixel actions.
                if secure || !recoverable {
                    return Err(error);
                }
                let click = Line::Click {
                    x: current.x + current.w / 2, y: current.y + current.h / 2,
                    button: lines::Button::Left, count: 1,
                };
                let mut events = plan::plan(&click, &m)?;
                if let AxAction::Insert(text) = &action {
                    events.extend(plan::plan(&Line::Type { text: text.clone() }, &m)?);
                }
                self.post(&c.cmd_id, &events, Some(target))?
            }
        };
        self.secure_focus = secure;
        Ok(json!({ "via": via, "element": read_back }))
    }

    /// Feed one user input event from the OS monitor. Esc twice stops the
    /// session for good; other user input NACKs what is in flight.
    ///
    /// Takeover follows the macOS client: it applies while commands are in
    /// flight or the agent holds a key or button, and not in background or
    /// guide mode (the user keeps working elsewhere there). Esc twice applies
    /// in every mode. Both let go of whatever the agent holds.
    pub fn on_user_event(&mut self, e: UserEvent) -> Result<Decision, String> {
        let interrupts = !matches!(self.cfg.mode, Mode::Background | Mode::Guide);
        let busy = interrupts && (self.task_active || !self.queue.is_empty() || !self.b.input.held().is_empty());
        self.set_pointer_tolerance(self.cfg.pointer_tolerance);
        let d = self.arbiter.observe(e, busy);
        if d != Decision::Ignore {
            self.playback.invalidate();
        }
        let scope = match d {
            Decision::Ignore => return Ok(d),
            Decision::Interrupt => NackScope::UserInput,
            Decision::KillAll => {
                self.stopped = true;
                NackScope::Escape
            }
        };
        let released = self.release_input();
        self.wake = None;
        if d == Decision::Interrupt {
            self.log.push("takeover: user input".into());
        }
        let cmd_ids: Vec<String> = self.queue.drain(..).map(|c| c.cmd_id).collect();
        let at = self.now();
        self.finished.extend(cmd_ids.iter().map(|id| CommandResult {
            cmd_id: id.clone(),
            ok: false,
            at,
            error: Some("bad_command: interrupted by the user".into()),
            observed: None,
        }));
        let nack = InputNack {
            scope,
            cmd_ids,
            released,
        };
        self.send(ev::INPUT_NACK, &nack)?;
        self.send_results()?;
        if d == Decision::KillAll {
            self.deny_pending_confirmation("confirmation cancelled by stop")?;
        }
        Ok(d)
    }

    /// `client.state` with the pointer and held keys. `frontmost` is the app
    /// in front, with the name the brain may be told; the session decides
    /// what may leave the client (`privacy::frontmost_for_wire`).
    pub fn send_state(
        &mut self,
        held: Vec<String>,
        pointer: Point,
        frontmost: Option<&FrontmostApp>,
        focus: Option<AxFocus>,
    ) -> Result<(), String> {
        let state = ClientState {
            held,
            frontmost_app: privacy::frontmost_for_wire(frontmost, &self.cfg.scope),
            pointer,
            drive_consent: (self.cfg.mode == Mode::Drive).then_some(self.cfg.drive_consent),
            ax_focus: focus,
        };
        self.send(ev::CLIENT_STATE, &state)
    }

    /// Report the machine to the brain (`client.state`), when something
    /// about it changed.
    ///
    /// The brain needs to know which app is in front (so it can tell that
    /// `open "X"` really brought X forward), which keys are down (so a stuck
    /// modifier is visible to the safety gate) and where the pointer is. As
    /// on the Mac, the pointer is reported coarsely (a 50-pixel grid) and a
    /// report goes out only on a change, so an idle session stays quiet.
    ///
    /// `force` reports even when the machine was read less than a moment
    /// ago: a command may have changed the app in front, and the brain must
    /// hear about it at once.
    pub fn publish_state(&mut self, force: bool) -> Result<(), String> {
        let now = Instant::now();
        if !force && now < self.next_state_check {
            return Ok(());
        }
        self.next_state_check = now + STATE_CHECK_INTERVAL;
        let held = self.held_keys();
        let pointer = self.pointer_position();
        let frontmost = self.frontmost_app();
        let focus = self.focused_element();
        let state = ClientState {
            held,
            frontmost_app: privacy::frontmost_for_wire(frontmost.as_ref(), &self.cfg.scope),
            pointer,
            drive_consent: (self.cfg.mode == Mode::Drive).then_some(self.cfg.drive_consent),
            ax_focus: focus,
        };
        // The coarse pointer decides whether anything changed: a pointer that
        // moved within one cell is the same report.
        let mut coarse = state.clone();
        coarse.pointer = Point {
            x: (state.pointer.x / 50.0).round() * 50.0,
            y: (state.pointer.y / 50.0).round() * 50.0,
        };
        if self.last_state.as_ref() == Some(&coarse) {
            return Ok(());
        }
        self.last_state = Some(coarse);
        self.send_state(state.held, state.pointer, frontmost.as_ref(), state.ax_focus)
    }

    /// The keys the agent holds down right now (`client.state`).
    pub fn held_keys(&self) -> Vec<String> {
        self.b.input.held()
    }

    /// Where the pointer is, in global points. (0, 0) when the platform
    /// cannot say: the brain only uses the pointer coarsely.
    pub fn pointer_position(&mut self) -> Point {
        match self.b.state.as_mut().and_then(|state| state.pointer()) {
            Some((x, y)) => Point { x, y },
            None => Point { x: 0.0, y: 0.0 },
        }
    }

    /// The app in front, with the name the brain may be told. None when the
    /// platform cannot say, or when nothing is in front.
    pub fn frontmost_app(&mut self) -> Option<FrontmostApp> {
        self.b.state.as_mut().and_then(|state| state.frontmost())
    }

    /// The element with keyboard focus in the app in front, as the Mac
    /// client reports it: the role and the name, never a value.
    ///
    /// The brain's safety gate needs it: a line that types a space or a
    /// line break lands on whatever has focus, and without a name for it
    /// the gate asks every time.
    ///
    /// In Private mode the focus is read from the bound target only, and
    /// only while that target is in front: another app's element name
    /// never leaves the client.
    pub fn focused_element(&mut self) -> Option<AxFocus> {
        let mut focus = self.b.state.as_mut().and_then(|state| state.focus())?;
        // The command that had run when the focus was read: the brain
        // throws away a focus report that a later focus-moving line may
        // have made stale (as the Mac client does).
        focus.after_cmd = self.last_ran_cmd.clone();
        let scope = self.cfg.scope.clone();
        match scope {
            // The bound target's own focus, and only while it is in front.
            CaptureScope::Private { binding, .. } => {
                let front = self.frontmost_app()?;
                (front.binding == binding).then_some(focus)
            }
            CaptureScope::FullScreen { .. } => Some(focus),
        }
    }

    /// The CLI prints these once at exit, after releasing input.
    pub fn refusal_hints(&self) -> impl Iterator<Item = String> + '_ {
        self.refusals.iter().map(|r| format!("{}: {}", r.cmd_id, r.hint))
    }
}

/// Exit, an error or a panic: never leave a key or button down.
impl<T: Transport> Drop for Client<T> {
    fn drop(&mut self) {
        let _ = self.release_input();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_hint_needs_one_unambiguous_input_family() {
        use crate::lines::parse;
        use crate::plan::plan;
        let m = Mapping {
            region: [0.0, 0.0, 10.0, 10.0],
            frame: [10, 10],
        };
        let planned = |l: &str| plan(&parse(l).unwrap(), &m).unwrap();
        assert_eq!(refusal_hint(&planned("click 1 1")), Some(POINTER_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned(r#"type "x""#)), Some(KEYBOARD_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned("press a")), Some(KEYBOARD_REFUSAL_HINT));
        assert_eq!(refusal_hint(&planned("wait 10")), None, "sleeps only");
        assert_eq!(refusal_hint(&[]), None, "nothing to post");
        let mixed = [planned("click 1 1"), planned("press a")].concat();
        assert_eq!(refusal_hint(&mixed), None, "both families: no guess");
    }
}
