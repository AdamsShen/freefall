use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::Duration;

use serde::Serialize;

use crate::audio::{AudioDiagnostic, AudioFactory, DuplexAudio};
use crate::credentials;
use crate::history::{HistoryRecorder, HistoryStore, ReplayRequest, TaskRecord};
use crate::live::{LiveSession, LiveUi};
use crate::speech::{
    self, SpeechEvent, SpeechFactory, SpeechOutput, SpeechSettings, SpeechStatus, SpeechUi, SpeechVoice,
};
use freefall_client_core::host::HostEvent;
use freefall_protocol::{LiveActivity, LiveState, LiveTranscript, TaskId};

pub const PROTOCOL_VERSION: u32 = 1;

pub trait Clock: Send + Sync {
    fn unix_millis(&self) -> u128;
}

#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn unix_millis(&self) -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureFlags {
    pub live_duplex: bool,
    pub rich_overlay: bool,
    pub history_v2: bool,
}

impl Default for FeatureFlags {
    fn default() -> Self {
        Self {
            live_duplex: true,
            rich_overlay: true,
            history_v2: true,
        }
    }
}

impl FeatureFlags {
    pub fn disabled() -> Self {
        Self {
            live_duplex: false,
            rich_overlay: false,
            history_v2: false,
        }
    }

    pub fn parse(spec: Option<&str>) -> Result<Self, String> {
        let mut flags = Self::disabled();
        let Some(spec) = spec.map(str::trim).filter(|spec| !spec.is_empty()) else {
            return Ok(Self::default());
        };
        for name in spec.split(',').map(str::trim).filter(|name| !name.is_empty()) {
            match name {
                "live_duplex" => flags.live_duplex = true,
                "rich_overlay" => flags.rich_overlay = true,
                "history_v2" => flags.history_v2 = true,
                unknown => return Err(format!("unknown feature: {unknown}")),
            }
        }
        Ok(flags)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub protocol_version: u32,
    pub revision: u64,
    pub startup_hidden: bool,
    pub tray_ready: bool,
    pub overlay_ready: bool,
    pub overlay_backend: String,
    pub hotkey_spec: String,
    pub hotkey_down: bool,
    pub orb_voice_down: bool,
    pub voice_input_active: bool,
    pub hotkey_presses: u64,
    pub command_box_requests: u64,
    pub shortcuts_ready: bool,
    pub consent_required: bool,
    pub consented: bool,
    pub screen_shared: bool,
    pub disclosure_recipients: Vec<String>,
    pub disclosure_accepted_recipients: Vec<String>,
    pub drive_consent_required: bool,
    pub drive_consented: bool,
    pub live_consented: bool,
    pub permissions: crate::permissions_store::PermissionSettings,
    pub audio_status: Option<String>,
    pub phase: String,
    pub webview2_version: Option<String>,
    pub features: FeatureFlags,
    pub history_warning: Option<String>,
    pub live: LiveUi,
    pub speech: SpeechUi,
    pub connected: bool,
    pub session_mode: String,
    pub session_error: Option<String>,
    pub provider_health: Option<crate::provider_health::ProviderHealthUi>,
    pub pending_confirm: Option<ConfirmPrompt>,
    pub current_task: Option<CurrentTaskUi>,
    pub current_answer: Option<String>,
    pub answer_insert: AnswerInsertUi,
    pub model_sees_drawings: bool,
    pub teaching: crate::session::TeachingUi,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AnswerInsertUi {
    #[default]
    Idle,
    Inserting,
    Inserted,
    Planned,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentTaskUi {
    pub id: String,
    pub state: String,
    pub title: String,
    pub notes: Vec<String>,
    pub started_at_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmPrompt {
    pub id: String,
    pub summary: String,
    pub countdown_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendEvent {
    pub protocol_version: u32,
    pub revision: u64,
    pub kind: String,
    pub snapshot: AppSnapshot,
}

pub trait EventSink: Send + Sync {
    fn publish(&self, event: BackendEvent);
}

#[derive(Debug, Default)]
pub struct NoopEventSink;

impl EventSink for NoopEventSink {
    fn publish(&self, _event: BackendEvent) {}
}

enum RuntimeCommand {
    Snapshot {
        reply: SyncSender<AppSnapshot>,
    },
    RequestConsent {
        reply: SyncSender<AppSnapshot>,
    },
    ApproveConsent {
        reply: SyncSender<Result<AppSnapshot, String>>,
    },
    DenyConsent {
        reply: SyncSender<AppSnapshot>,
    },
    SetPermissions {
        settings: crate::permissions_store::PermissionSettings,
        disclosure_covered: bool,
        disclosure_recipients: Vec<String>,
        disclosure_accepted: Vec<String>,
        reply: SyncSender<AppSnapshot>,
    },
    SetDisclosure {
        recipients: Vec<String>,
        accepted: Vec<String>,
        covered: bool,
        reply: SyncSender<AppSnapshot>,
    },
    RequestDriveConsent {
        reply: SyncSender<Result<AppSnapshot, String>>,
    },
    ApproveDriveConsent {
        reply: SyncSender<Result<AppSnapshot, String>>,
    },
    DenyDriveConsent {
        reply: SyncSender<AppSnapshot>,
    },
    SetHotkey {
        down: bool,
        reply: SyncSender<()>,
    },
    SetOrbVoice {
        down: bool,
        reply: SyncSender<Result<(), String>>,
    },
    SetTrayReady {
        reply: SyncSender<()>,
    },
    SetOverlayReady {
        reply: SyncSender<()>,
    },
    OpenCommandBox {
        reply: SyncSender<()>,
    },
    SetShortcutsReady {
        reply: SyncSender<()>,
    },
    SetTeaching {
        ui: crate::session::TeachingUi,
    },
    Log {
        event: String,
        detail: String,
    },
    HistoryApply {
        event: HostEvent,
        reply: SyncSender<()>,
    },
    CancelWork {
        reply: SyncSender<AppSnapshot>,
    },
    DismissCurrentAnswer {
        reply: SyncSender<AppSnapshot>,
    },
    AnswerInsertState {
        state: AnswerInsertUi,
        reply: SyncSender<()>,
    },
    HistoryConfirmation {
        confirm_id: String,
        reply: SyncSender<()>,
    },
    HistoryList {
        query: String,
        reply: SyncSender<Vec<TaskRecord>>,
    },
    HistoryReplay {
        task_id: String,
        reply: SyncSender<Result<ReplayRequest, String>>,
    },
    HistoryLog {
        task_id: String,
        reply: SyncSender<Result<String, String>>,
    },
    LiveStart {
        reply: SyncSender<AppSnapshot>,
    },
    LiveConsent {
        reply: SyncSender<AppSnapshot>,
    },
    LiveStop {
        reply: SyncSender<AppSnapshot>,
    },
    LiveState {
        state: LiveState,
        reply: SyncSender<()>,
    },
    LiveActivity {
        activity: LiveActivity,
        reply: SyncSender<()>,
    },
    LiveTranscript {
        transcript: LiveTranscript,
        reply: SyncSender<()>,
    },
    LiveDisconnected {
        reason: String,
        reply: SyncSender<()>,
    },
    LiveFinishStop {
        reply: SyncSender<()>,
    },
    VoiceStart {
        reply: SyncSender<Result<(), String>>,
    },
    VoiceStop {
        reply: SyncSender<()>,
    },
    LiveInput {
        reply: SyncSender<Option<Vec<u8>>>,
    },
    LivePlay {
        generation: u64,
        pcm: Vec<u8>,
        reply: SyncSender<Result<(), String>>,
    },
    LiveAudioDiagnostics {
        reply: SyncSender<Vec<AudioDiagnostic>>,
    },
    SelectMicrophone {
        device_id: Option<String>,
        reply: SyncSender<Result<(), String>>,
    },
    SetSpeechSettings {
        settings: SpeechSettings,
        reply: SyncSender<Result<AppSnapshot, String>>,
    },
    SetSpeechApiKey {
        api_key: String,
        reply: SyncSender<Result<AppSnapshot, String>>,
    },
    ClearSpeechApiKey {
        reply: SyncSender<Result<AppSnapshot, String>>,
    },
    SpeechTest {
        reply: SyncSender<Result<AppSnapshot, String>>,
    },
    SpeechStop {
        reply: SyncSender<AppSnapshot>,
    },
    SpeechSay {
        text: String,
        reply: SyncSender<()>,
    },
    SpeechStatus {
        event: SpeechEvent,
    },
    AudioDiagnostic {
        kind: String,
        detail: String,
        reply: SyncSender<()>,
    },
    SessionStatus {
        connected: bool,
        mode: Option<String>,
        error: Option<String>,
        reply: SyncSender<()>,
    },
    ProviderHealth {
        issue: Option<crate::provider_health::ProviderIssue>,
        reply: SyncSender<()>,
    },
    ClearSessionError {
        reply: SyncSender<()>,
    },
    SetConfirm {
        confirm: Option<ConfirmPrompt>,
        reply: SyncSender<()>,
    },
    SetDrawingVisibility {
        visible: bool,
        reply: SyncSender<AppSnapshot>,
    },
    Shutdown {
        reply: SyncSender<()>,
    },
}

#[derive(Clone)]
pub struct ControllerClient {
    commands: SyncSender<RuntimeCommand>,
    features: FeatureFlags,
}

pub struct ControllerWorker {
    client: ControllerClient,
    join: Option<thread::JoinHandle<()>>,
}

impl ControllerWorker {
    pub fn start(
        snapshot: AppSnapshot,
        log_path: PathBuf,
        history_path: PathBuf,
        clock: Arc<dyn Clock>,
        events: Arc<dyn EventSink>,
        audio_factory: AudioFactory,
    ) -> Result<Self, String> {
        Self::start_with_speech_factory(
            snapshot,
            log_path,
            history_path,
            clock,
            events,
            audio_factory,
            speech::system_factory(),
        )
    }

    pub(crate) fn start_with_speech_factory(
        mut snapshot: AppSnapshot,
        log_path: PathBuf,
        history_path: PathBuf,
        clock: Arc<dyn Clock>,
        events: Arc<dyn EventSink>,
        audio_factory: AudioFactory,
        speech_factory: SpeechFactory,
    ) -> Result<Self, String> {
        snapshot.protocol_version = PROTOCOL_VERSION;
        snapshot.revision = 0;
        let features = snapshot.features;
        let log = EventLog::new(log_path, clock.clone());
        let _ = File::create(log.path());
        log.write("controller_start", env!("CARGO_PKG_VERSION"));
        let (tx, rx) = mpsc::sync_channel(64);
        let speech_tx = tx.clone();
        let join = thread::Builder::new()
            .name("freefall-controller".into())
            .spawn(move || {
                run(
                    rx,
                    speech_tx,
                    snapshot,
                    log,
                    history_path,
                    clock,
                    events,
                    audio_factory,
                    speech_factory,
                )
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            client: ControllerClient { commands: tx, features },
            join: Some(join),
        })
    }

    pub fn client(&self) -> ControllerClient {
        self.client.clone()
    }

    pub fn shutdown(mut self) -> Result<(), String> {
        self.client.shutdown()?;
        if let Some(join) = self.join.take() {
            join.join().map_err(|_| "controller worker panicked".to_string())?;
        }
        Ok(())
    }
}

impl ControllerClient {
    fn request_snapshot<T>(&self, build: impl FnOnce(SyncSender<T>) -> RuntimeCommand) -> Result<T, String> {
        let (reply, receiver) = mpsc::sync_channel(1);
        self.commands
            .send(build(reply))
            .map_err(|_| "controller is unavailable".to_string())?;
        receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "controller did not answer in time".to_string())
    }

    pub fn snapshot(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::Snapshot { reply })
    }

    pub fn request_consent(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::RequestConsent { reply })
    }

    pub fn approve_consent(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::ApproveConsent { reply })?
    }

    pub fn deny_consent(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::DenyConsent { reply })
    }

    pub fn set_permissions(
        &self,
        settings: crate::permissions_store::PermissionSettings,
        disclosure_covered: bool,
        disclosure_recipients: Vec<String>,
        disclosure_accepted: Vec<String>,
    ) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::SetPermissions {
            settings,
            disclosure_covered,
            disclosure_recipients,
            disclosure_accepted,
            reply,
        })
    }

    pub fn set_disclosure(
        &self,
        recipients: Vec<String>,
        accepted: Vec<String>,
        covered: bool,
    ) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::SetDisclosure {
            recipients,
            accepted,
            covered,
            reply,
        })
    }

    pub fn request_drive_consent(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::RequestDriveConsent { reply })?
    }

    pub fn approve_drive_consent(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::ApproveDriveConsent { reply })?
    }

    pub fn deny_drive_consent(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::DenyDriveConsent { reply })
    }

    pub fn set_hotkey(&self, down: bool) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SetHotkey { down, reply })
    }

    pub fn set_orb_voice(&self, down: bool) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SetOrbVoice { down, reply })?
    }

    pub fn set_tray_ready(&self) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SetTrayReady { reply })
    }

    pub fn set_overlay_ready(&self) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SetOverlayReady { reply })
    }

    pub fn open_command_box(&self) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::OpenCommandBox { reply })
    }

    pub fn set_shortcuts_ready(&self) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SetShortcutsReady { reply })
    }

    pub fn teaching_ui(&self, ui: crate::session::TeachingUi) -> Result<(), String> {
        self.commands
            .try_send(RuntimeCommand::SetTeaching { ui })
            .map_err(|_| "controller queue is full or unavailable".to_string())
    }

    pub fn log(&self, event: impl Into<String>, detail: impl Into<String>) -> Result<(), String> {
        self.commands
            .send(RuntimeCommand::Log {
                event: event.into(),
                detail: detail.into(),
            })
            .map_err(|_| "controller is unavailable".to_string())
    }

    pub fn history_apply(&self, event: HostEvent) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::HistoryApply { event, reply })
    }

    pub fn cancel_work(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::CancelWork { reply })
    }

    pub fn dismiss_current_answer(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::DismissCurrentAnswer { reply })
    }

    pub fn answer_insert_state(&self, state: AnswerInsertUi) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::AnswerInsertState { state, reply })
    }

    pub fn history_confirmation(&self, confirm_id: impl Into<String>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::HistoryConfirmation {
            confirm_id: confirm_id.into(),
            reply,
        })
    }

    pub fn history_list(&self, query: impl Into<String>) -> Result<Vec<TaskRecord>, String> {
        self.request_snapshot(|reply| RuntimeCommand::HistoryList {
            query: query.into(),
            reply,
        })
    }

    pub fn history_replay(&self, task_id: impl Into<String>) -> Result<ReplayRequest, String> {
        self.request_snapshot(|reply| RuntimeCommand::HistoryReplay {
            task_id: task_id.into(),
            reply,
        })?
    }

    pub fn history_log(&self, task_id: impl Into<String>) -> Result<String, String> {
        self.request_snapshot(|reply| RuntimeCommand::HistoryLog {
            task_id: task_id.into(),
            reply,
        })?
    }

    pub fn live_start(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveStart { reply })
    }

    pub fn live_consent(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveConsent { reply })
    }

    pub fn live_stop(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveStop { reply })
    }

    pub fn live_state(&self, state: LiveState) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveState { state, reply })
    }

    pub fn live_activity(&self, activity: LiveActivity) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveActivity { activity, reply })
    }

    pub fn live_transcript(&self, transcript: LiveTranscript) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveTranscript { transcript, reply })
    }

    pub fn live_disconnected(&self, reason: impl Into<String>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveDisconnected {
            reason: reason.into(),
            reply,
        })
    }

    pub fn live_finish_stop(&self) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveFinishStop { reply })
    }

    pub fn voice_start(&self) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::VoiceStart { reply })?
    }

    pub fn voice_stop(&self) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::VoiceStop { reply })
    }

    pub fn live_input(&self) -> Result<Option<Vec<u8>>, String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveInput { reply })
    }

    pub fn live_play(&self, generation: u64, pcm: Vec<u8>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::LivePlay { generation, pcm, reply })?
    }

    pub fn live_audio_diagnostics(&self) -> Result<Vec<AudioDiagnostic>, String> {
        self.request_snapshot(|reply| RuntimeCommand::LiveAudioDiagnostics { reply })
    }

    pub fn select_microphone(&self, device_id: Option<String>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SelectMicrophone { device_id, reply })?
    }

    pub fn set_speech_settings(&self, settings: SpeechSettings) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::SetSpeechSettings { settings, reply })?
    }

    pub fn set_speech_api_key(&self, api_key: String) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::SetSpeechApiKey { api_key, reply })?
    }

    pub fn clear_speech_api_key(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::ClearSpeechApiKey { reply })?
    }

    pub fn speech_test(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::SpeechTest { reply })?
    }

    pub fn speech_stop(&self) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::SpeechStop { reply })
    }

    pub fn speech_say(&self, text: impl Into<String>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SpeechSay {
            text: text.into(),
            reply,
        })
    }

    pub fn audio_diagnostic(&self, kind: impl Into<String>, detail: impl Into<String>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::AudioDiagnostic {
            kind: kind.into(),
            detail: detail.into(),
            reply,
        })
    }

    pub fn session_status(&self, connected: bool, error: Option<String>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SessionStatus {
            connected,
            mode: None,
            error,
            reply,
        })
    }

    pub fn session_status_with_mode(
        &self,
        connected: bool,
        mode: impl Into<String>,
        error: Option<String>,
    ) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SessionStatus {
            connected,
            mode: Some(mode.into()),
            error,
            reply,
        })
    }

    pub fn provider_health(&self, issue: Option<crate::provider_health::ProviderIssue>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::ProviderHealth { issue, reply })
    }

    pub fn clear_session_error(&self) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::ClearSessionError { reply })
    }

    pub fn set_confirm(&self, confirm: Option<ConfirmPrompt>) -> Result<(), String> {
        self.request_snapshot(|reply| RuntimeCommand::SetConfirm { confirm, reply })
    }

    pub fn set_drawing_visibility(&self, visible: bool) -> Result<AppSnapshot, String> {
        self.request_snapshot(|reply| RuntimeCommand::SetDrawingVisibility { visible, reply })
    }

    pub fn require_feature(&self, check: impl FnOnce(FeatureFlags) -> bool) -> Result<(), String> {
        if check(self.features) {
            Ok(())
        } else {
            Err("feature is disabled".into())
        }
    }

    pub fn shutdown(&self) -> Result<(), String> {
        let (reply, receiver) = mpsc::sync_channel(1);
        self.commands
            .send(RuntimeCommand::Shutdown { reply })
            .map_err(|_| "controller is unavailable".to_string())?;
        receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "controller shutdown timed out".to_string())
    }
}

struct Runtime {
    snapshot: AppSnapshot,
    log: EventLog,
    events: Arc<dyn EventSink>,
    history_store: HistoryStore,
    history: HistoryRecorder,
    live: LiveSession,
    clock: Arc<dyn Clock>,
    audio_factory: AudioFactory,
    audio: Option<Box<dyn DuplexAudio>>,
    voice_active: bool,
    speech: Option<SpeechOutput>,
    speech_path: PathBuf,
    system_voices: Vec<SpeechVoice>,
    provider_health_sequence: u64,
}

impl Runtime {
    fn changed(&mut self, kind: &str, change: impl FnOnce(&mut AppSnapshot) -> bool) {
        if change(&mut self.snapshot) {
            self.snapshot.revision = self.snapshot.revision.saturating_add(1);
            self.events.publish(BackendEvent {
                protocol_version: PROTOCOL_VERSION,
                revision: self.snapshot.revision,
                kind: kind.into(),
                snapshot: self.snapshot.clone(),
            });
        }
    }

    fn now_ms(&self) -> u64 {
        self.clock.unix_millis().try_into().unwrap_or(u64::MAX)
    }

    fn persist_history(&mut self) {
        if !self.snapshot.features.history_v2 {
            return;
        }
        match self.history_store.save(self.history.records_for_disk()) {
            Ok(()) => {
                let save_warning = self
                    .snapshot
                    .history_warning
                    .as_deref()
                    .is_some_and(|warning| warning.starts_with("history save failed:"));
                if save_warning {
                    self.snapshot.history_warning = None;
                    self.snapshot.revision = self.snapshot.revision.saturating_add(1);
                    self.events.publish(BackendEvent {
                        protocol_version: PROTOCOL_VERSION,
                        revision: self.snapshot.revision,
                        kind: "history_recovered".into(),
                        snapshot: self.snapshot.clone(),
                    });
                }
            }
            Err(error) => {
                let warning = format!("history save failed: {error}");
                if self.snapshot.history_warning.as_deref() != Some(warning.as_str()) {
                    self.snapshot.history_warning = Some(warning.clone());
                    self.snapshot.revision = self.snapshot.revision.saturating_add(1);
                    self.log.write("history_save_failed", &warning);
                    self.events.publish(BackendEvent {
                        protocol_version: PROTOCOL_VERSION,
                        revision: self.snapshot.revision,
                        kind: "history_warning".into(),
                        snapshot: self.snapshot.clone(),
                    });
                }
            }
        }
    }

    fn publish_live(&mut self, kind: &str) {
        let live = self.live.ui();
        self.changed(kind, |snapshot| {
            if snapshot.live == live {
                false
            } else {
                snapshot.live = live;
                true
            }
        });
    }

    fn set_audio_status(&mut self, status: Option<String>) {
        self.changed("audio_status", |snapshot| {
            if snapshot.audio_status == status {
                false
            } else {
                snapshot.audio_status = status.clone();
                true
            }
        });
    }

    fn start_audio(&mut self) -> Result<(), String> {
        if !self.snapshot.features.live_duplex || self.audio.is_some() {
            return Ok(());
        }
        match (self.audio_factory)() {
            Ok(audio) => {
                let generation = self.live.ui().generation;
                audio.interrupt(generation);
                self.audio = Some(audio);
                self.set_audio_status(Some("WASAPI shared-mode audio active".into()));
                self.log.write("audio_started", "wasapi-shared");
                Ok(())
            }
            Err(error) => {
                self.set_audio_status(Some(format!("audio unavailable: {error}")));
                self.log.write("audio_start_failed", &error);
                Err(error)
            }
        }
    }

    fn invalidate_audio(&mut self) {
        let generation = self.live.ui().generation;
        if let Some(audio) = self.audio.as_mut() {
            audio.interrupt(generation);
        }
    }

    fn stop_audio(&mut self) {
        let generation = self.live.ui().generation;
        if let Some(mut audio) = self.audio.take() {
            audio.interrupt(generation);
            audio.stop();
            self.set_audio_status(None);
            self.voice_active = false;
            self.log.write("audio_stopped", "capture-and-render-released");
        }
    }

    fn live_owns_audio(&self) -> bool {
        self.voice_active
            || !matches!(
                self.live.ui().phase,
                crate::live::LivePhase::Off | crate::live::LivePhase::Failed
            )
    }

    fn set_voice_input_active(&mut self, active: bool) {
        self.changed("voice_input", |snapshot| {
            if snapshot.voice_input_active == active {
                false
            } else {
                snapshot.voice_input_active = active;
                true
            }
        });
    }

    fn clear_voice_inputs(&mut self, kind: &str, clear_hotkey: bool) {
        self.voice_active = false;
        self.changed(kind, |snapshot| {
            let mut changed = false;
            if snapshot.orb_voice_down {
                snapshot.orb_voice_down = false;
                changed = true;
            }
            if snapshot.voice_input_active {
                snapshot.voice_input_active = false;
                changed = true;
            }
            if clear_hotkey && snapshot.hotkey_down {
                snapshot.hotkey_down = false;
                changed = true;
            }
            changed
        });
    }

    fn stop_speech(&mut self) {
        if let Some(speech) = self.speech.as_ref() {
            speech.stop();
        }
        let status = if self.snapshot.speech.enabled {
            "ready"
        } else {
            "disabled"
        };
        self.changed("speech", |snapshot| {
            let changed = snapshot.speech.status != status || snapshot.speech.error.is_some();
            snapshot.speech.status = status.into();
            snapshot.speech.error = None;
            changed
        });
    }

    fn speech_say(&mut self, text: &str) {
        if !self.snapshot.speech.enabled || self.live_owns_audio() {
            return;
        }
        let result = self
            .speech
            .as_ref()
            .ok_or_else(|| "speech worker is unavailable".to_string())
            .and_then(|speech| {
                speech.say(
                    self.snapshot.speech.engine,
                    text,
                    self.snapshot.speech.rate,
                    self.snapshot.speech.voice.as_deref(),
                )
            });
        if let Err(error) = result {
            self.set_speech_status(SpeechStatus::Error, Some(error));
        }
    }

    fn observe_host_event(&mut self, event: &HostEvent) {
        match event {
            HostEvent::Task {
                task_id,
                state,
                title,
                notes,
                ..
            } => {
                let now = self.now_ms();
                let id = match task_id {
                    TaskId::Int(value) => value.to_string(),
                    TaskId::Str(value) => value.clone(),
                };
                let terminal = matches!(state.as_str(), "done" | "stopped" | "failed");
                let state = bounded_text(state, 32);
                let title = bounded_text(title, 500);
                let notes = notes
                    .iter()
                    .take(20)
                    .map(|note| bounded_text(note, 1_000))
                    .collect::<Vec<_>>();
                self.changed("current_task", |snapshot| {
                    let previous = snapshot.current_task.as_ref();
                    let new_task = previous.is_none_or(|task| {
                        task.id != id || (matches!(task.state.as_str(), "done" | "stopped" | "failed") && !terminal)
                    });
                    let started_at_ms = previous
                        .filter(|task| task.id == id)
                        .and_then(|task| task.started_at_ms)
                        .or(Some(now));
                    let ended_at_ms = terminal.then_some(now);
                    let next = CurrentTaskUi {
                        id: id.clone(),
                        state: state.clone(),
                        title: title.clone(),
                        notes: notes.clone(),
                        started_at_ms,
                        ended_at_ms,
                    };
                    let changed = snapshot.current_task.as_ref() != Some(&next)
                        || (new_task
                            && (snapshot.current_answer.take().is_some()
                                || snapshot.answer_insert != AnswerInsertUi::Idle));
                    if new_task {
                        snapshot.answer_insert = AnswerInsertUi::Idle;
                    }
                    snapshot.current_task = Some(next);
                    changed
                });
            }
            HostEvent::Stopped => {
                self.stop_speech();
                if self.snapshot.pending_confirm.is_some()
                    || self.snapshot.answer_insert == AnswerInsertUi::Inserting
                    || self
                        .snapshot
                        .current_task
                        .as_ref()
                        .is_some_and(|task| matches!(task.state.as_str(), "active" | "queued"))
                {
                    let now = self.now_ms();
                    self.changed("current_task_stopped", |snapshot| {
                        let had_confirmation = snapshot.pending_confirm.take().is_some();
                        let insert_changed = snapshot.answer_insert == AnswerInsertUi::Inserting;
                        if insert_changed {
                            snapshot.answer_insert = AnswerInsertUi::Failed;
                        }
                        let mut task_changed = false;
                        if let Some(task) = snapshot.current_task.as_mut() {
                            if matches!(task.state.as_str(), "active" | "queued") {
                                task.state = "stopped".into();
                                task.ended_at_ms = Some(now);
                                task_changed = true;
                            }
                        }
                        had_confirmation || insert_changed || task_changed
                    });
                }
            }
            _ => {}
        }
    }

    fn set_speech_status(&mut self, status: SpeechStatus, error: Option<String>) {
        self.changed("speech_status", |snapshot| {
            let (status, error) = if snapshot.speech.enabled {
                (status.as_str(), error)
            } else {
                ("disabled", None)
            };
            let changed = snapshot.speech.status != status || snapshot.speech.error != error;
            snapshot.speech.status = status.into();
            snapshot.speech.error = error.clone();
            changed
        });
    }
}

fn run(
    commands: Receiver<RuntimeCommand>,
    command_tx: SyncSender<RuntimeCommand>,
    mut snapshot: AppSnapshot,
    log: EventLog,
    history_path: PathBuf,
    clock: Arc<dyn Clock>,
    events: Arc<dyn EventSink>,
    audio_factory: AudioFactory,
    speech_factory: SpeechFactory,
) {
    let now = clock.unix_millis().try_into().unwrap_or(u64::MAX);
    let mut history_store = HistoryStore::new(history_path.clone());
    let mut history = HistoryRecorder::from_records(Vec::new(), "dry-run");
    let mut had_unfinished = false;
    let mut migrated_legacy = 0;
    if snapshot.features.history_v2 {
        let loaded = history_store.load(now);
        had_unfinished = loaded
            .records
            .iter()
            .any(|task| matches!(task.state.as_str(), "active" | "queued"));
        migrated_legacy = loaded.migrated_legacy;
        snapshot.history_warning = loaded.warning.clone();
        history = HistoryRecorder::from_records(loaded.records, "dry-run");
    }
    history.interrupted_after_restart(now);
    let speech_path = speech::settings_path(&history_path);
    let stored_speech = speech::load_settings(&speech_path);
    let mut speech_settings = if stored_speech.validate().is_ok() {
        stored_speech
    } else {
        SpeechSettings::default()
    };
    let system_voices = speech::installed_voices();
    let voices = speech::voices_for_engine(speech_settings.engine, &system_voices);
    let selected_voice_missing = speech_settings
        .voice
        .as_ref()
        .is_some_and(|selected| !voices.iter().any(|voice| &voice.id == selected));
    if selected_voice_missing {
        speech_settings.voice = None;
        let _ = speech::update_settings(&speech_path, &speech_settings);
    }
    snapshot.speech = SpeechUi::from_settings(&speech_settings);
    snapshot.speech.voices = voices;
    snapshot.speech.openai_configured = speech::openai_key_configured();
    let speech = SpeechOutput::start(speech_factory, move |event| {
        let _ = command_tx.try_send(RuntimeCommand::SpeechStatus { event });
    })
    .map_err(|error| {
        snapshot.speech.status = "error".into();
        snapshot.speech.error = Some(error);
    })
    .ok();
    let mut runtime = Runtime {
        snapshot,
        log,
        events,
        history_store,
        history,
        live: LiveSession::default(),
        clock,
        audio_factory,
        audio: None,
        voice_active: false,
        speech,
        speech_path,
        system_voices,
        provider_health_sequence: 0,
    };
    if migrated_legacy > 0 || had_unfinished {
        runtime.persist_history();
        if runtime.snapshot.history_warning.is_none() {
            runtime.log.write(
                "history_recovered",
                &format!("migrated={}; interrupted={}", migrated_legacy, had_unfinished),
            );
        }
    }
    while let Ok(command) = commands.recv() {
        match command {
            RuntimeCommand::Snapshot { reply } => {
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::RequestConsent { reply } => {
                runtime.changed("consent_requested", |snapshot| {
                    if snapshot.consented || snapshot.consent_required {
                        false
                    } else {
                        snapshot.consent_required = true;
                        snapshot.screen_shared = false;
                        snapshot.phase = "awaiting_consent".into();
                        true
                    }
                });
                runtime.log.write("consent_requested", "screen_sent=false");
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::ApproveConsent { reply } => {
                if !runtime.snapshot.consent_required {
                    let _ = reply.send(Err("consent was not requested".into()));
                    continue;
                }
                runtime.changed("consent_approved", |snapshot| {
                    let previously_configured = snapshot.permissions.configured;
                    snapshot.consent_required = false;
                    snapshot.consented = true;
                    snapshot.screen_shared = true;
                    snapshot.phase = "shared".into();
                    snapshot.permissions.screen_share = true;
                    if !previously_configured {
                        snapshot.permissions.configured = true;
                        snapshot.permissions.microphone = true;
                    }
                    true
                });
                crate::overlay_native::set_state("shared");
                runtime
                    .log
                    .write("consent_approved", "screen_sent=false; simulated_share=true");
                let _ = reply.send(Ok(runtime.snapshot.clone()));
            }
            RuntimeCommand::DenyConsent { reply } => {
                runtime.stop_speech();
                runtime.invalidate_audio();
                runtime.stop_audio();
                runtime.clear_voice_inputs("voice_input", true);
                runtime.changed("consent_denied", |snapshot| {
                    let changed = snapshot.consent_required || snapshot.consented || snapshot.screen_shared;
                    snapshot.consent_required = false;
                    snapshot.consented = false;
                    snapshot.screen_shared = false;
                    snapshot.drive_consent_required = false;
                    snapshot.drive_consented = false;
                    snapshot.live_consented = false;
                    snapshot.phase = "denied".into();
                    if snapshot.permissions.configured {
                        snapshot.permissions.screen_share = false;
                    } else {
                        snapshot.permissions = Default::default();
                    }
                    changed
                });
                runtime.log.write("consent_denied", "screen_sent=false");
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::SetPermissions {
                settings,
                disclosure_covered,
                disclosure_recipients,
                disclosure_accepted,
                reply,
            } => {
                let effective = crate::permissions_store::PermissionSettings {
                    configured: settings.configured,
                    screen_share: disclosure_covered && settings.screen_share,
                    microphone: disclosure_covered && settings.microphone,
                    drive: disclosure_covered && settings.screen_share && settings.drive,
                    live: disclosure_covered && settings.screen_share && settings.microphone && settings.live,
                };
                let previous = runtime.snapshot.permissions;
                let was_screen_shared = runtime.snapshot.screen_shared;
                if !effective.screen_share && (was_screen_shared || effective.microphone) {
                    runtime.stop_speech();
                    runtime.invalidate_audio();
                    runtime.stop_audio();
                    runtime.clear_voice_inputs("voice_input", true);
                } else if !effective.microphone && previous.microphone {
                    runtime.stop_speech();
                    runtime.invalidate_audio();
                    runtime.stop_audio();
                    runtime.clear_voice_inputs("voice_input", true);
                }
                let live_phase = runtime.live.ui().phase;
                if !effective.live
                    && !matches!(live_phase, crate::live::LivePhase::Off | crate::live::LivePhase::Failed)
                {
                    let _plan = runtime.live.stop();
                    runtime.invalidate_audio();
                    runtime.stop_audio();
                    runtime.publish_live("live_consent_revoked");
                }
                runtime.changed("permissions_updated", |snapshot| {
                    snapshot.permissions = settings;
                    snapshot.disclosure_recipients = disclosure_recipients.clone();
                    snapshot.disclosure_accepted_recipients = disclosure_accepted.clone();
                    snapshot.consented = effective.screen_share;
                    snapshot.screen_shared = effective.screen_share;
                    snapshot.consent_required = !disclosure_covered && settings.screen_share;
                    snapshot.drive_consent_required = false;
                    snapshot.drive_consented = effective.drive;
                    snapshot.live_consented = effective.live;
                    snapshot.phase = if effective.screen_share {
                        "shared".into()
                    } else if disclosure_covered {
                        "denied".into()
                    } else {
                        "awaiting_consent".into()
                    };
                    settings != previous
                        || snapshot.disclosure_recipients != disclosure_recipients
                        || snapshot.disclosure_accepted_recipients != disclosure_accepted
                        || was_screen_shared != effective.screen_share
                });
                crate::overlay_native::set_state(if effective.screen_share { "shared" } else { "denied" });
                runtime.log.write(
                    "permissions_updated",
                    &format!(
                        "screen={}; microphone={}; drive={}; live={}; disclosure_covered={}",
                        effective.screen_share,
                        effective.microphone,
                        effective.drive,
                        effective.live,
                        disclosure_covered
                    ),
                );
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::SetDisclosure {
                recipients,
                accepted,
                covered,
                reply,
            } => {
                if !covered {
                    runtime.stop_speech();
                }
                runtime.changed("data_disclosure", |snapshot| {
                    let was_accepted = snapshot.consented || snapshot.screen_shared;
                    let before = (
                        snapshot.consented,
                        snapshot.screen_shared,
                        snapshot.consent_required,
                        snapshot.drive_consented,
                        snapshot.live_consented,
                        snapshot.phase.clone(),
                    );
                    let changed_disclosure = snapshot.disclosure_recipients != recipients
                        || snapshot.disclosure_accepted_recipients != accepted;
                    snapshot.disclosure_recipients = recipients.clone();
                    snapshot.disclosure_accepted_recipients = accepted.clone();
                    if snapshot.permissions.configured {
                        let screen = covered && snapshot.permissions.screen_share;
                        let drive = screen && snapshot.permissions.drive;
                        let live = screen && snapshot.permissions.microphone && snapshot.permissions.live;
                        let pending_consent = !covered
                            && (was_accepted || snapshot.permissions.screen_share || snapshot.consent_required);
                        snapshot.consented = screen;
                        snapshot.screen_shared = screen;
                        snapshot.consent_required = pending_consent;
                        snapshot.drive_consent_required = false;
                        snapshot.drive_consented = drive;
                        snapshot.live_consented = live;
                        snapshot.phase = if screen {
                            "shared".into()
                        } else if pending_consent {
                            "awaiting_consent".into()
                        } else {
                            "denied".into()
                        };
                    } else if covered {
                        snapshot.consented = true;
                        snapshot.screen_shared = true;
                        snapshot.consent_required = false;
                        snapshot.drive_consent_required = false;
                        snapshot.phase = "shared".into();
                        snapshot.permissions.screen_share = true;
                        snapshot.permissions.microphone = true;
                        snapshot.permissions.drive = snapshot.drive_consented;
                        snapshot.permissions.live = snapshot.live_consented;
                    } else if was_accepted {
                        snapshot.consented = false;
                        snapshot.screen_shared = false;
                        snapshot.consent_required = true;
                        snapshot.drive_consent_required = false;
                        snapshot.drive_consented = false;
                        snapshot.phase = "awaiting_consent".into();
                        snapshot.permissions.screen_share = false;
                        snapshot.permissions.microphone = false;
                        snapshot.permissions.drive = false;
                        snapshot.permissions.live = snapshot.live_consented;
                    } else {
                        snapshot.permissions.screen_share = snapshot.screen_shared;
                        snapshot.permissions.microphone = snapshot.consented;
                        snapshot.permissions.drive = snapshot.drive_consented;
                        snapshot.permissions.live = snapshot.live_consented;
                    }
                    changed_disclosure
                        || before
                            != (
                                snapshot.consented,
                                snapshot.screen_shared,
                                snapshot.consent_required,
                                snapshot.drive_consented,
                                snapshot.live_consented,
                                snapshot.phase.clone(),
                            )
                });
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::RequestDriveConsent { reply } => {
                if !runtime.snapshot.consented {
                    let _ = reply.send(Err(
                        "screen and microphone consent is required before Drive consent".into()
                    ));
                    continue;
                }
                runtime.changed("drive_consent_requested", |snapshot| {
                    if snapshot.drive_consent_required || snapshot.drive_consented {
                        false
                    } else {
                        snapshot.drive_consent_required = true;
                        true
                    }
                });
                runtime.log.write("drive_consent_requested", "drive_enabled=false");
                let _ = reply.send(Ok(runtime.snapshot.clone()));
            }
            RuntimeCommand::ApproveDriveConsent { reply } => {
                if !runtime.snapshot.drive_consent_required {
                    let _ = reply.send(Err("Drive consent was not requested".into()));
                    continue;
                }
                runtime.changed("drive_consent_approved", |snapshot| {
                    let previously_configured = snapshot.permissions.configured;
                    snapshot.drive_consent_required = false;
                    snapshot.drive_consented = true;
                    snapshot.permissions.drive = true;
                    if !previously_configured {
                        snapshot.permissions.configured = true;
                        snapshot.permissions.screen_share = snapshot.screen_shared;
                        snapshot.permissions.microphone = snapshot.consented;
                        snapshot.permissions.live = snapshot.live_consented;
                    }
                    true
                });
                runtime.log.write("drive_consent_approved", "drive_enabled=true");
                let _ = reply.send(Ok(runtime.snapshot.clone()));
            }
            RuntimeCommand::DenyDriveConsent { reply } => {
                runtime.changed("drive_consent_denied", |snapshot| {
                    let changed = snapshot.drive_consent_required || snapshot.drive_consented;
                    snapshot.drive_consent_required = false;
                    snapshot.drive_consented = false;
                    snapshot.permissions.drive = false;
                    changed
                });
                runtime.log.write("drive_consent_denied", "drive_enabled=false");
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::SetHotkey { down, reply } => {
                if down {
                    runtime.stop_speech();
                }
                runtime.changed("hotkey", |snapshot| {
                    snapshot.hotkey_down = down;
                    if down {
                        snapshot.hotkey_presses = snapshot.hotkey_presses.saturating_add(1);
                    }
                    true
                });
                runtime.log.write(
                    if down { "hotkey_down" } else { "hotkey_up" },
                    &runtime.snapshot.hotkey_spec,
                );
                let _ = reply.send(());
            }
            RuntimeCommand::SetOrbVoice { down, reply } => {
                let result = if down {
                    let live_available = matches!(
                        runtime.live.ui().phase,
                        crate::live::LivePhase::Off | crate::live::LivePhase::Failed
                    );
                    if !runtime.snapshot.features.live_duplex {
                        Err("feature is disabled".to_string())
                    } else if !runtime.snapshot.consented || !runtime.snapshot.connected {
                        Err("voice requires an approved connected session".to_string())
                    } else if !runtime.snapshot.permissions.microphone {
                        Err("enable microphone access in Permission settings before speaking".to_string())
                    } else if !live_available {
                        Err("Live already owns the audio endpoints".to_string())
                    } else {
                        runtime.stop_speech();
                        runtime.changed("orb_voice", |snapshot| {
                            if snapshot.orb_voice_down {
                                false
                            } else {
                                snapshot.orb_voice_down = true;
                                true
                            }
                        });
                        runtime.log.write("orb_voice_down", "push-to-talk toggled");
                        Ok(())
                    }
                } else {
                    runtime.changed("orb_voice", |snapshot| {
                        if snapshot.orb_voice_down {
                            snapshot.orb_voice_down = false;
                            true
                        } else {
                            false
                        }
                    });
                    runtime.log.write("orb_voice_up", "push-to-talk toggled");
                    Ok(())
                };
                let _ = reply.send(result);
            }
            RuntimeCommand::SetTrayReady { reply } => {
                runtime.changed("tray_ready", |snapshot| {
                    snapshot.tray_ready = true;
                    true
                });
                runtime.log.write("tray_ready", "tauri-native-tray");
                let _ = reply.send(());
            }
            RuntimeCommand::SetOverlayReady { reply } => {
                let backend = crate::overlay_native::backend_name().to_string();
                runtime.changed("overlay_ready", |snapshot| {
                    snapshot.overlay_ready = true;
                    snapshot.overlay_backend = backend.clone();
                    true
                });
                let detail = runtime.snapshot.overlay_backend.clone();
                runtime.log.write("overlay_ready", &detail);
                let _ = reply.send(());
            }
            RuntimeCommand::OpenCommandBox { reply } => {
                runtime.changed("command_box_focus", |snapshot| {
                    snapshot.command_box_requests = snapshot.command_box_requests.saturating_add(1);
                    true
                });
                let _ = reply.send(());
            }
            RuntimeCommand::SetShortcutsReady { reply } => {
                runtime.changed("shortcuts_ready", |snapshot| {
                    if snapshot.shortcuts_ready {
                        false
                    } else {
                        snapshot.shortcuts_ready = true;
                        true
                    }
                });
                let _ = reply.send(());
            }
            RuntimeCommand::SetTeaching { ui } => runtime.changed("teaching", |snapshot| {
                if snapshot.teaching == ui {
                    return false;
                }
                snapshot.teaching = ui;
                true
            }),
            RuntimeCommand::Log { event, detail } => runtime.log.write(&event, &detail),
            RuntimeCommand::HistoryApply { event, reply } => {
                runtime.observe_host_event(&event);
                if !runtime.snapshot.features.history_v2 {
                    let _ = reply.send(());
                    continue;
                }
                let before = runtime.history.records().to_vec();
                runtime.history.apply(event, runtime.now_ms());
                if runtime.history.records() != before {
                    runtime.persist_history();
                }
                let _ = reply.send(());
            }
            RuntimeCommand::CancelWork { reply } => {
                runtime.stop_speech();
                runtime.invalidate_audio();
                runtime.stop_audio();
                let now = runtime.now_ms();
                runtime.changed("work_cancelled", |snapshot| {
                    let had_confirmation = snapshot.pending_confirm.take().is_some();
                    let insert_changed = snapshot.answer_insert == AnswerInsertUi::Inserting;
                    if insert_changed {
                        snapshot.answer_insert = AnswerInsertUi::Failed;
                    }
                    let voice_changed = snapshot.orb_voice_down || snapshot.hotkey_down || snapshot.voice_input_active;
                    snapshot.orb_voice_down = false;
                    snapshot.hotkey_down = false;
                    snapshot.voice_input_active = false;
                    let task_changed = snapshot.current_task.as_mut().is_some_and(|task| {
                        if matches!(task.state.as_str(), "active" | "queued") {
                            task.state = "stopped".into();
                            task.ended_at_ms = Some(now);
                            true
                        } else {
                            false
                        }
                    });
                    had_confirmation || insert_changed || voice_changed || task_changed
                });
                runtime.voice_active = false;
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::DismissCurrentAnswer { reply } => {
                runtime.changed("current_answer_dismissed", |snapshot| {
                    let had_answer = snapshot.current_answer.take().is_some();
                    let reset_insert = snapshot.answer_insert != AnswerInsertUi::Idle;
                    snapshot.answer_insert = AnswerInsertUi::Idle;
                    had_answer || reset_insert
                });
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::AnswerInsertState { state, reply } => {
                runtime.changed("answer_insert", |snapshot| {
                    if snapshot.answer_insert == state {
                        false
                    } else {
                        snapshot.answer_insert = state;
                        true
                    }
                });
                let _ = reply.send(());
            }
            RuntimeCommand::HistoryConfirmation { confirm_id, reply } => {
                if !runtime.snapshot.features.history_v2 {
                    let _ = reply.send(());
                    continue;
                }
                let before = runtime.history.records().to_vec();
                runtime.history.finish_confirmation(&confirm_id, runtime.now_ms());
                if runtime.history.records() != before {
                    runtime.persist_history();
                }
                let _ = reply.send(());
            }
            RuntimeCommand::HistoryList { query, reply } => {
                let records = if runtime.snapshot.features.history_v2 {
                    runtime.history.search(&query)
                } else {
                    Vec::new()
                };
                let _ = reply.send(records);
            }
            RuntimeCommand::HistoryReplay { task_id, reply } => {
                let result = if runtime.snapshot.features.history_v2 {
                    runtime.history.replay_request(&task_id)
                } else {
                    Err("feature is disabled".into())
                };
                let _ = reply.send(result);
            }
            RuntimeCommand::HistoryLog { task_id, reply } => {
                let result = if runtime.snapshot.features.history_v2 {
                    runtime.history.redacted_log(&task_id)
                } else {
                    Err("feature is disabled".into())
                };
                let _ = reply.send(result);
            }
            RuntimeCommand::LiveStart { reply } => {
                runtime.stop_speech();
                runtime.voice_active = false;
                runtime.clear_voice_inputs("voice_input", true);
                runtime.live.request_start(runtime.snapshot.live_consented);
                runtime.stop_audio();
                runtime.publish_live("live_start_requested");
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::LiveConsent { reply } => {
                runtime.snapshot.live_consented = true;
                runtime.snapshot.permissions.live = true;
                runtime.snapshot.permissions.microphone = true;
                if !runtime.snapshot.permissions.configured {
                    runtime.snapshot.permissions.configured = true;
                    runtime.snapshot.permissions.screen_share = runtime.snapshot.screen_shared;
                    runtime.snapshot.permissions.drive = runtime.snapshot.drive_consented;
                }
                if runtime.live.grant_consent() {
                    runtime.publish_live("live_consent_granted");
                } else {
                    let live = runtime.live.ui();
                    runtime.changed("live_consent_granted", |snapshot| {
                        snapshot.live = live;
                        true
                    });
                }
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::LiveStop { reply } => {
                runtime.stop_speech();
                let _plan = runtime.live.stop();
                runtime.invalidate_audio();
                runtime.stop_audio();
                runtime.clear_voice_inputs("voice_input", true);
                if !runtime.snapshot.permissions.configured {
                    runtime.snapshot.permissions.live = false;
                }
                runtime.publish_live("live_stop_requested");
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::LiveState { state, reply } => {
                if state.on {
                    runtime.stop_speech();
                }
                runtime.live.apply_brain_state(&state);
                if state.on
                    && matches!(
                        runtime.live.ui().phase,
                        crate::live::LivePhase::On
                            | crate::live::LivePhase::SilentObserving
                            | crate::live::LivePhase::Interrupted
                    )
                {
                    if let Err(error) = runtime.start_audio() {
                        runtime.live.disconnected(format!("audio start failed: {error}"));
                    }
                } else {
                    runtime.stop_audio();
                    if !state.on {
                        runtime.clear_voice_inputs("voice_input", true);
                    }
                }
                runtime.publish_live("live_state");
                let _ = reply.send(());
            }
            RuntimeCommand::LiveActivity { activity, reply } => {
                runtime.live.apply_activity(&activity);
                if activity.interrupted == Some(true) {
                    runtime.invalidate_audio();
                }
                runtime.publish_live("live_activity");
                let _ = reply.send(());
            }
            RuntimeCommand::LiveTranscript { transcript, reply } => {
                runtime.live.apply_transcript(&transcript);
                runtime.publish_live("live_transcript");
                let _ = reply.send(());
            }
            RuntimeCommand::LiveDisconnected { reason, reply } => {
                runtime.stop_speech();
                runtime.live.disconnected(reason);
                runtime.invalidate_audio();
                runtime.stop_audio();
                runtime.clear_voice_inputs("voice_input", true);
                runtime.publish_live("live_disconnected");
                let _ = reply.send(());
            }
            RuntimeCommand::LiveFinishStop { reply } => {
                runtime.live.finish_stop();
                runtime.publish_live("live_stopped");
                let _ = reply.send(());
            }
            RuntimeCommand::VoiceStart { reply } => {
                let live_available = matches!(
                    runtime.live.ui().phase,
                    crate::live::LivePhase::Off | crate::live::LivePhase::Failed
                );
                let result = if runtime.voice_active {
                    Ok(())
                } else if !runtime.snapshot.features.live_duplex {
                    Err("feature is disabled".to_string())
                } else if !runtime.snapshot.consented || !runtime.snapshot.connected {
                    Err("voice requires an approved connected session".to_string())
                } else if !runtime.snapshot.permissions.microphone {
                    Err("microphone permission is disabled in settings".to_string())
                } else if !live_available {
                    Err("Live already owns the audio endpoints".to_string())
                } else {
                    runtime.stop_speech();
                    runtime.stop_audio();
                    match runtime.start_audio() {
                        Ok(()) => {
                            runtime.voice_active = true;
                            runtime.set_voice_input_active(true);
                            Ok(())
                        }
                        Err(error) => Err(error),
                    }
                };
                let _ = reply.send(result);
            }
            RuntimeCommand::VoiceStop { reply } => {
                runtime.voice_active = false;
                runtime.invalidate_audio();
                runtime.stop_audio();
                runtime.set_voice_input_active(false);
                let _ = reply.send(());
            }
            RuntimeCommand::LiveInput { reply } => {
                let input = runtime.audio.as_ref().and_then(|audio| audio.next_input());
                let _ = reply.send(input);
            }
            RuntimeCommand::LivePlay { generation, pcm, reply } => {
                let current = runtime.live.ui().generation;
                let result = if generation != current {
                    Err("stale playback generation".to_string())
                } else {
                    runtime
                        .audio
                        .as_ref()
                        .ok_or_else(|| "Live audio is not open".to_string())
                        .and_then(|audio| audio.play(current, pcm))
                };
                let _ = reply.send(result);
            }
            RuntimeCommand::LiveAudioDiagnostics { reply } => {
                let mut diagnostics = Vec::new();
                if let Some(audio) = runtime.audio.as_ref() {
                    while let Some(diagnostic) = audio.next_diagnostic() {
                        diagnostics.push(diagnostic);
                    }
                }
                let _ = reply.send(diagnostics);
            }
            RuntimeCommand::SelectMicrophone { device_id, reply } => {
                let result = runtime
                    .audio
                    .as_ref()
                    .map(|audio| audio.select_microphone(device_id.as_deref()))
                    .unwrap_or(Ok(()));
                let _ = reply.send(result);
            }
            RuntimeCommand::SetSpeechSettings { settings, reply } => {
                if let Err(error) = settings.validate() {
                    let _ = reply.send(Err(error));
                    continue;
                }
                let mut settings = settings;
                let voices = speech::voices_for_engine(settings.engine, &runtime.system_voices);
                if settings
                    .voice
                    .as_ref()
                    .is_some_and(|selected| !voices.iter().any(|voice| &voice.id == selected))
                {
                    let changing_engine = settings.engine != runtime.snapshot.speech.engine
                        && settings.voice == runtime.snapshot.speech.voice;
                    if changing_engine {
                        settings.voice = None;
                    } else {
                        let _ = reply.send(Err("the selected speech voice is unavailable for this engine".into()));
                        continue;
                    }
                }
                match speech::update_settings(&runtime.speech_path, &settings) {
                    Ok(settings) => {
                        runtime.stop_speech();
                        let mut speech = SpeechUi::from_settings(&settings);
                        speech.voices = voices;
                        speech.openai_configured = speech::openai_key_configured();
                        runtime.changed("speech_settings", |snapshot| {
                            let changed = snapshot.speech != speech;
                            snapshot.speech = speech.clone();
                            changed
                        });
                    }
                    Err(error) => {
                        runtime.snapshot.speech.error = Some(error.clone());
                        runtime.snapshot.speech.status = "error".into();
                        let _ = reply.send(Err(error));
                        continue;
                    }
                }
                let _ = reply.send(Ok(runtime.snapshot.clone()));
            }
            RuntimeCommand::SetSpeechApiKey { api_key, reply } => match credentials::save_openai_key(&api_key) {
                Ok(()) => {
                    runtime.changed("speech_api_key", |snapshot| {
                        let changed = !snapshot.speech.openai_configured;
                        snapshot.speech.openai_configured = true;
                        changed
                    });
                    let _ = reply.send(Ok(runtime.snapshot.clone()));
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            RuntimeCommand::ClearSpeechApiKey { reply } => match credentials::clear_openai_key() {
                Ok(()) => {
                    runtime.changed("speech_api_key", |snapshot| {
                        let changed = snapshot.speech.openai_configured;
                        snapshot.speech.openai_configured = speech::openai_key_configured();
                        changed
                    });
                    let _ = reply.send(Ok(runtime.snapshot.clone()));
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            RuntimeCommand::SpeechTest { reply } => {
                let result = if !runtime.snapshot.speech.enabled {
                    Err("enable reply voice before playing a test".to_string())
                } else if runtime.live_owns_audio() {
                    Err("Live already owns the audio output".to_string())
                } else {
                    runtime.stop_speech();
                    runtime
                        .speech
                        .as_ref()
                        .ok_or_else(|| "speech worker is unavailable".to_string())
                        .and_then(|speech| {
                            speech.say(
                                runtime.snapshot.speech.engine,
                                "Freefall 语音回复已经准备好。",
                                runtime.snapshot.speech.rate,
                                runtime.snapshot.speech.voice.as_deref(),
                            )
                        })
                        .map(|()| runtime.snapshot.clone())
                };
                let _ = reply.send(result);
            }
            RuntimeCommand::SpeechStop { reply } => {
                runtime.stop_speech();
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::SpeechSay { text, reply } => {
                runtime.changed("current_answer", |snapshot| {
                    if snapshot.current_answer.as_deref() == Some(text.as_str()) {
                        false
                    } else {
                        snapshot.current_answer = Some(bounded_text(&text, 120_000));
                        snapshot.answer_insert = AnswerInsertUi::Idle;
                        true
                    }
                });
                runtime.speech_say(&text);
                let _ = reply.send(());
            }
            RuntimeCommand::SpeechStatus { event } => {
                runtime.set_speech_status(event.status, event.error);
            }
            RuntimeCommand::AudioDiagnostic { kind, detail, reply } => {
                let status = match kind.as_str() {
                    "audio_recovered" => format!("audio recovered: {detail}"),
                    "capture_recovering" | "render_recovering" => {
                        format!("audio reconnecting: {detail}")
                    }
                    "audio_start_failed" | "audio_silent" | "audio_retry_failed" => {
                        format!("audio silent: {detail}")
                    }
                    "default_device_changed" => "default audio endpoint changed".into(),
                    "device_query_failed" => format!("audio device query failed: {detail}"),
                    _ => format!("{kind}: {detail}"),
                };
                runtime.set_audio_status(Some(status));
                runtime.log.write(&kind, &detail);
                let _ = reply.send(());
            }
            RuntimeCommand::SessionStatus {
                connected,
                mode,
                error,
                reply,
            } => {
                if !connected {
                    runtime.stop_speech();
                    runtime.voice_active = false;
                    runtime.invalidate_audio();
                    runtime.stop_audio();
                }
                runtime.changed("session_status", |snapshot| {
                    let mut changed = snapshot.connected != connected || snapshot.session_error != error;
                    snapshot.connected = connected;
                    if let Some(mode) = mode {
                        changed |= snapshot.session_mode != mode;
                        snapshot.session_mode = mode;
                    }
                    snapshot.session_error = error;
                    if !connected || snapshot.session_error.is_none() {
                        changed |= snapshot.provider_health.take().is_some();
                    }
                    if !connected {
                        snapshot.pending_confirm = None;
                        changed |= snapshot.orb_voice_down || snapshot.hotkey_down || snapshot.voice_input_active;
                        snapshot.orb_voice_down = false;
                        snapshot.hotkey_down = false;
                        snapshot.voice_input_active = false;
                    }
                    changed
                });
                let _ = reply.send(());
            }
            RuntimeCommand::ProviderHealth { issue, reply } => {
                let health = issue.map(|issue| {
                    runtime.provider_health_sequence = runtime.provider_health_sequence.saturating_add(1);
                    crate::provider_health::ProviderHealthUi::from_issue(issue, runtime.provider_health_sequence)
                });
                runtime.changed("provider_health", |snapshot| {
                    if snapshot.provider_health == health {
                        false
                    } else {
                        snapshot.provider_health = health;
                        true
                    }
                });
                let _ = reply.send(());
            }
            RuntimeCommand::ClearSessionError { reply } => {
                runtime.changed("session_error_cleared", |snapshot| {
                    let changed = snapshot.session_error.is_some() || snapshot.provider_health.is_some();
                    snapshot.session_error = None;
                    snapshot.provider_health = None;
                    changed
                });
                let _ = reply.send(());
            }
            RuntimeCommand::SetConfirm { confirm, reply } => {
                runtime.changed("confirmation", |snapshot| {
                    if snapshot.pending_confirm == confirm {
                        false
                    } else {
                        snapshot.pending_confirm = confirm;
                        true
                    }
                });
                let _ = reply.send(());
            }
            RuntimeCommand::SetDrawingVisibility { visible, reply } => {
                runtime.changed("drawing_visibility", |snapshot| {
                    if snapshot.model_sees_drawings == visible {
                        false
                    } else {
                        snapshot.model_sees_drawings = visible;
                        true
                    }
                });
                let _ = reply.send(runtime.snapshot.clone());
            }
            RuntimeCommand::Shutdown { reply } => {
                runtime.stop_speech();
                runtime.live.stop();
                runtime.invalidate_audio();
                runtime.stop_audio();
                if let Some(speech) = runtime.speech.take() {
                    speech.shutdown();
                }
                runtime.persist_history();
                runtime.log.write("controller_stop", "shutdown");
                let _ = reply.send(());
                break;
            }
        }
    }
}

fn bounded_text(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect::<String>().trim().to_string()
}

struct EventLog {
    path: PathBuf,
    clock: Arc<dyn Clock>,
}

impl EventLog {
    fn new(path: PathBuf, clock: Arc<dyn Clock>) -> Self {
        Self { path, clock }
    }

    fn path(&self) -> &PathBuf {
        &self.path
    }

    fn write(&self, event: &str, detail: &str) {
        let detail = detail.replace(['\r', '\n'], " ");
        let event = event.replace(['\r', '\n'], " ");
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&self.path) {
            let _ = writeln!(file, "{}\t{}\t{}", self.clock.unix_millis(), event, detail);
        }
    }
}
