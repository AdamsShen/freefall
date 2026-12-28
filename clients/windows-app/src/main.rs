#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};

use app_notes::AppNotesStore;
use brain_service::{BrainLaunchOptions, BrainManager, BrainRuntimeStatus, EnsuredBrain};
use brain_settings::{BrainRuntimeSettings, BrainSettingsStore};
use content_settings::{ContentSettings, ContentSettingsStore};
use diagnostic_report::ReportFacts;
use history::{HistoryStore, ReplayRequest, TaskRecord};
use live_credentials::LiveKeyStatus;
use live_settings::{LiveProvider, LiveSettings};
use local_stt::LocalSpeechManager;
use memory_store::MemoryStore;
use model_readiness::{ChatGptPlanProbe, ModelReadiness, OllamaDiscovery};
use model_settings::{
    BRAIN_PROVIDER_ENV, ModelChoice, ModelProvider, ModelProviderStatus, ModelSettings, ModelSettingsStatus,
};
use runtime::{
    AppSnapshot, BackendEvent, Clock, ControllerClient, ControllerWorker, EventSink, FeatureFlags, NoopEventSink,
    SystemClock,
};
use safety_settings::{SafetySettings, SafetySettingsStore};
use session::SessionClient;
use speech::SpeechSettings;
use stt_settings::{SttKeyStatus, SttMode, SttProvider, SttSettings, SttSettingsStatus, SttSettingsStore};

mod annotation_store;
mod app_notes;
mod audio;
#[cfg(windows)]
mod audio_win;
mod brain_service;
mod brain_settings;
mod capability_readiness;
mod chatgpt_plan;
mod compact_orb;
mod consent_store;
mod content_settings;
mod credentials;
mod demo_first_task;
mod diagnostic_report;
mod emergency_stop;
mod focus;
mod history;
mod hotkey;
mod key_verification;
mod live;
mod live_credentials;
mod live_settings;
mod local_stt;
mod memory_store;
mod model_credentials;
mod model_readiness;
#[cfg(windows)]
mod model_service;
mod model_settings;
mod ollama_lifecycle;
mod onboarding;
#[cfg(windows)]
mod overlay_native;
mod permissions_store;
mod parity_integration;
mod pointer_tolerance;
mod privacy_policy;
mod provider_health;
mod rich_overlay;
mod runtime;
mod safety_settings;
mod session;
mod shortcuts;
mod speech;
mod startup_registration;
mod stt_credentials;
mod stt_settings;
#[cfg(test)]
mod testing;
mod tray_presence;
mod update_manager;
mod webview2;

const HOTKEY: &str = "ctrl+shift+space";
const EVENT_NAME: &str = "freefall-backend-event";
const DEFAULT_BRAIN_URL: &str = "ws://127.0.0.1:8765/v1/session";

#[derive(Clone)]
struct ConnectionSettings {
    url: String,
    mode: String,
    private: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ModelAvailabilityReport {
    readiness: ModelReadiness,
    ollama: Option<OllamaDiscovery>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct BrainRestartResult {
    restarted: bool,
    status: BrainRuntimeStatus,
}

#[derive(Clone)]
struct AppState {
    controller: ControllerClient,
    session: SessionClient,
    annotation_path: PathBuf,
    consent_path: PathBuf,
    permissions_path: PathBuf,
    brain: Arc<BrainManager>,
    brain_settings: Arc<BrainSettingsStore>,
    content_settings: Arc<ContentSettingsStore>,
    memory: Arc<MemoryStore>,
    app_notes: Arc<AppNotesStore>,
    safety_settings: Arc<SafetySettingsStore>,
    log_path: PathBuf,
    live_settings: Arc<LiveSettings>,
    model_settings: Arc<ModelSettings>,
    stt_settings: Arc<SttSettingsStore>,
    local_stt: Arc<LocalSpeechManager>,
    shortcuts: Arc<shortcuts::ShortcutStore>,
    onboarding: Arc<onboarding::OnboardingStore>,
    pointer_tolerance: Arc<pointer_tolerance::PointerToleranceStore>,
    chatgpt_sign_in: Arc<chatgpt_plan::ChatGptSignIn>,
    ollama: Arc<ollama_lifecycle::OllamaLifecycle>,
    updates: Arc<update_manager::UpdateManager>,
    last_connection: Arc<Mutex<Option<ConnectionSettings>>>,
    orb_position: compact_orb::PositionStore,
    /// The app that had the keyboard before Freefall took it. A Drive
    /// approval has to give the keyboard back, or the agent's next `type`
    /// lands in Freefall's own window.
    focus: Arc<focus::FocusKeeper>,
}

struct TauriEventSink(AppHandle);

impl EventSink for TauriEventSink {
    fn publish(&self, event: BackendEvent) {
        let _ = self.0.emit(EVENT_NAME, event);
    }
}

fn ensure_owned_brain(state: &AppState, url: &str) -> Result<EnsuredBrain, String> {
    let environment = brain_runtime_environment(state);
    let ensured = state.brain.ensure_with_env(url, &environment)?;
    let _ = state.controller.log(
        "brain_ready",
        format!(
            "url={}; started_by_app={}; moved={}",
            ensured.url,
            ensured.started_by_app,
            ensured.moved.as_deref().unwrap_or("none")
        ),
    );
    Ok(ensured)
}

fn connect_requested(
    state: &AppState,
    settings: ConnectionSettings,
    resume_live: Option<String>,
) -> Result<(), String> {
    let planner = state.model_settings.selected().map(|choice| choice.provider);
    let demo = planner == Some(ModelProvider::Demo);
    let settings = apply_effective_planner_mode(planner, settings);
    let snapshot = state.controller.snapshot()?;
    if settings.mode == "drive" && !snapshot.drive_consented {
        return Err("approve Drive control separately before connecting".into());
    }
    if settings.mode == "background" && settings.private.is_none() {
        return Err("Background mode needs a target application".into());
    }
    let ensured = if state.brain_settings.current().auto_start {
        ensure_owned_brain(state, &settings.url)?
    } else {
        let _ = state
            .controller
            .log("brain_auto_start_disabled", "using an existing local brain");
        EnsuredBrain {
            url: settings.url.clone(),
            owner_token: None,
            started_by_app: false,
            moved: None,
            generation: 0,
        }
    };
    state.session.reconnect_with_owner(
        ensured.url,
        settings.mode.clone(),
        settings.private.clone(),
        ensured.owner_token,
        if demo { None } else { resume_live },
    )?;
    *state.last_connection.lock().unwrap_or_else(|error| error.into_inner()) = Some(settings);
    Ok(())
}

fn effective_planner_mode(provider: Option<ModelProvider>, requested: &str) -> String {
    if provider == Some(ModelProvider::Demo) && requested != "guide" {
        "dry-run".into()
    } else {
        requested.to_string()
    }
}

fn apply_effective_planner_mode(
    planner: Option<ModelProvider>,
    mut settings: ConnectionSettings,
) -> ConnectionSettings {
    settings.mode = effective_planner_mode(planner, &settings.mode);
    settings
}

fn normalized_connection_mode(
    planner: Option<ModelProvider>,
    connection: &ConnectionSettings,
    drive_consented: bool,
) -> String {
    let mut mode = effective_planner_mode(planner, &connection.mode);
    if (mode == "drive" && !drive_consented) || (mode == "background" && connection.private.is_none()) {
        mode = "dry-run".into();
    }
    mode
}

fn sync_saved_connection_mode(
    state: &AppState,
    planner: Option<ModelProvider>,
    drive_consented: bool,
) -> Option<ConnectionSettings> {
    let mut saved = state.last_connection.lock().unwrap_or_else(|error| error.into_inner());
    let connection = saved.as_mut()?;
    connection.mode = normalized_connection_mode(planner, connection, drive_consented);
    Some(connection.clone())
}

fn reconnect_if_mode_changed(
    state: &AppState,
    snapshot: &AppSnapshot,
    connection: ConnectionSettings,
) -> Result<(), String> {
    if !snapshot.connected || snapshot.session_mode == connection.mode {
        return Ok(());
    }
    if snapshot.session_mode == "drive" && connection.mode != "drive" {
        state.session.revoke_drive()?;
    }
    state
        .session
        .reconnect_with_owner(connection.url, connection.mode, connection.private, None, None)
}

fn spawn_auto_connect(state: AppState, url: String) {
    let thread_state = state.clone();
    if let Err(error) = thread::Builder::new()
        .name("freefall-startup-session".into())
        .spawn(move || {
            let auto_start = thread_state.brain_settings.current().auto_start;
            let consented = thread_state
                .controller
                .snapshot()
                .map(|snapshot| snapshot.consented)
                .unwrap_or(false);
            let result = if consented {
                connect_requested(
                    &thread_state,
                    ConnectionSettings {
                        url,
                        mode: "dry-run".into(),
                        private: None,
                    },
                    None,
                )
            } else if auto_start {
                ensure_owned_brain(&thread_state, &url).map(|_| ())
            } else {
                Ok(())
            };
            if let Err(error) = result {
                let event = if consented {
                    "auto_connect_failed"
                } else {
                    "auto_start_failed"
                };
                let _ = thread_state.controller.log(event, error);
            }
        })
    {
        let _ = state.controller.log("startup_session_thread_failed", error.to_string());
    }
}

fn stop_live_if_running(state: &AppState) -> Result<(), String> {
    let before = state.controller.snapshot()?;
    if matches!(before.live.phase, live::LivePhase::Off | live::LivePhase::Failed) {
        return Ok(());
    }
    let snapshot = state.controller.live_stop()?;
    if live_stop_reaches_session(&before) {
        let _ = state.session.live_stop(snapshot.live.generation);
    }
    Ok(())
}

fn brain_runtime_environment(state: &AppState) -> Vec<(String, String)> {
    let mut values = BTreeMap::new();
    for (name, value) in live_credentials::runtime_environment() {
        values.insert(name, value);
    }
    let stt = state.stt_settings.current();
    for (name, value) in stt.runtime_environment() {
        values.insert(name, value);
    }
    if let Some(provider) = stt.cloud_provider()
        && let Some((name, value)) = stt_credentials::runtime_environment(provider)
    {
        values.insert(name, value);
    }
    if let Some(choice) = state.model_settings.selected() {
        for (name, value) in model_credentials::runtime_environment(choice.provider) {
            values.insert(name, value);
        }
        values.insert(BRAIN_PROVIDER_ENV.into(), choice.spec());
        if choice.provider == ModelProvider::ChatGpt {
            if let Some(codex) = parity_integration::find_codex() {
                values.insert("FREEFALL_CODEX_BIN".into(), codex.to_string_lossy().into_owned());
            }
        }
    }
    let supplied = values
        .keys()
        .filter(|name| name.ends_with("_API_KEY"))
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    values.insert("FREEFALL_APP_KEYS".into(), supplied);
    values.into_iter().collect()
}

fn restart_brain_for_runtime_settings(state: &AppState) -> Result<bool, String> {
    let snapshot = state.controller.snapshot()?;
    let planner = state.model_settings.selected().map(|choice| choice.provider);
    let saved_connection = sync_saved_connection_mode(state, planner, snapshot.drive_consented);
    let wants_live = if planner != Some(ModelProvider::Demo) && should_resume_live(&snapshot) {
        let provider = state.live_settings.selected();
        live_credentials::has(provider)
    } else {
        false
    };
    let disclosure = refresh_data_disclosure(state, wants_live)?;
    let resume_live = if disclosure.consented && wants_live {
        Some(state.live_settings.selected().brain_spec().to_string())
    } else {
        None
    };
    if !disclosure.consented {
        let _ = state.session.disconnect();
    }
    let auto_start = state.brain_settings.current().auto_start;
    if auto_start || !disclosure.consented || planner == Some(ModelProvider::Demo) {
        stop_live_if_running(state)?;
    }
    if !auto_start {
        let _ = state
            .controller
            .log("brain_restart_skipped", "automatic start is disabled");
        if disclosure.consented
            && let Some(connection) = saved_connection
        {
            reconnect_if_mode_changed(state, &snapshot, connection)?;
        }
        return Ok(false);
    }
    let requested_url = state
        .last_connection
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .map(|connection| connection.url.clone())
        .unwrap_or_else(|| DEFAULT_BRAIN_URL.into());
    let environment = brain_runtime_environment(state);
    let ensured = state.brain.restart(&requested_url, &environment)?;
    let _ = state.controller.log(
        "brain_restart_for_keys",
        format!("url={}; started_by_app={}", ensured.url, ensured.started_by_app),
    );
    if !ensured.started_by_app {
        let _ = state.controller.log(
            "brain_external_unchanged",
            "saved Live keys are only passed to a brain started by this app",
        );
        if disclosure.consented
            && let Some(connection) = saved_connection
        {
            reconnect_if_mode_changed(state, &snapshot, connection)?;
        }
        return Ok(false);
    }
    if disclosure.consented
        && let Some(connection) = saved_connection
    {
        state.session.reconnect_with_owner(
            ensured.url,
            connection.mode,
            connection.private,
            ensured.owner_token,
            resume_live,
        )?;
    }
    Ok(true)
}

fn provider_label(provider: LiveProvider) -> &'static str {
    match provider {
        LiveProvider::GeminiLive => "Gemini Live",
        LiveProvider::OpenAiRealtime => "OpenAI Realtime",
        LiveProvider::QwenOmni => "Qwen Omni",
    }
}

fn planner_is_demo(state: &AppState) -> bool {
    state
        .model_settings
        .selected()
        .is_some_and(|choice| choice.provider == ModelProvider::Demo)
}

fn migrate_saved_magpie_selection(settings: &ModelSettings) -> Result<bool, String> {
    if settings.selected().is_some() {
        return Ok(false);
    }
    #[cfg(windows)]
    if let Some(saved) = model_service::saved_selection() {
        settings.select(ModelProvider::Magpie.as_str(), &saved.model)?;
        return Ok(true);
    }
    let _ = settings;
    Ok(false)
}

fn current_disclosure_recipients(state: &AppState, include_live: bool) -> Result<Vec<String>, String> {
    let selected = state.model_settings.selected();
    let planner = selected.as_ref().map(|choice| choice.provider).unwrap_or_default();
    let mut recipients = Vec::new();
    match planner {
        ModelProvider::OpenRouter => {
            recipients.push("planner:openrouter".into());
            let model = selected
                .as_ref()
                .map(|choice| choice.model.to_ascii_lowercase())
                .unwrap_or_default();
            let upstream = if model.starts_with("anthropic/") || model.starts_with("claude") {
                Some("planner:anthropic")
            } else if model.starts_with("openai/") || model.starts_with("gpt") {
                Some("planner:openai")
            } else if model.starts_with("google/") || model.starts_with("gemini") {
                Some("planner:google")
            } else if model.starts_with("deepseek/") {
                Some("planner:deepseek")
            } else if model.starts_with("qwen/") || model.starts_with("alibaba/") {
                Some("planner:alibaba")
            } else {
                Some("planner:other-vendor")
            };
            if let Some(upstream) = upstream {
                recipients.push(upstream.into());
            }
        }
        ModelProvider::OpenAi => recipients.push("planner:openai".into()),
        ModelProvider::Anthropic => recipients.push("planner:anthropic".into()),
        ModelProvider::Gemini => recipients.push("planner:google".into()),
        ModelProvider::DeepSeek => recipients.push("planner:deepseek".into()),
        ModelProvider::ChatGpt => recipients.push("planner:openai".into()),
        ModelProvider::Local => recipients.push("planner:local".into()),
        ModelProvider::Magpie => recipients.push("planner:magpie".into()),
        ModelProvider::Demo => recipients.push("planner:demo".into()),
    }
    if include_live {
        recipients.push(
            match state.live_settings.selected() {
                LiveProvider::GeminiLive => "live:google",
                LiveProvider::OpenAiRealtime => "live:openai",
                LiveProvider::QwenOmni => "live:alibaba",
            }
            .into(),
        );
    }
    if let Some(provider) = state.stt_settings.current().cloud_provider() {
        recipients.push(stt_disclosure_recipient(provider).into());
    }
    let snapshot = state.controller.snapshot()?;
    if snapshot.speech.enabled && matches!(snapshot.speech.engine, speech::SpeechEngineKind::Openai) {
        recipients.push("speech:openai".into());
    }
    recipients.sort();
    recipients.dedup();
    Ok(recipients)
}

fn stt_disclosure_recipient(provider: SttProvider) -> &'static str {
    match provider {
        SttProvider::OpenAi => "stt:openai",
        SttProvider::Gemini => "stt:google",
        SttProvider::DeepSeek => "stt:deepseek",
    }
}

fn refresh_data_disclosure(state: &AppState, include_live: bool) -> Result<AppSnapshot, String> {
    let recipients = current_disclosure_recipients(state, include_live)?;
    let accepted = consent_store::accepted_recipients(&state.consent_path);
    let covered = consent_store::covers(&accepted, &recipients);
    state.controller.set_disclosure(recipients, accepted, covered)
}

fn apply_persisted_permissions(state: &AppState) -> Result<AppSnapshot, String> {
    let settings = permissions_store::load(&state.permissions_path);
    let recipients = current_disclosure_recipients(state, settings.live)?;
    let accepted = consent_store::accepted_recipients(&state.consent_path);
    let covered = consent_store::covers(&accepted, &recipients);
    state
        .controller
        .set_permissions(settings, covered, recipients, accepted)
}

fn effective_permissions(
    settings: permissions_store::PermissionSettings,
    covered: bool,
) -> permissions_store::PermissionSettings {
    let screen_share = covered && settings.screen_share;
    permissions_store::PermissionSettings {
        configured: settings.configured,
        screen_share,
        microphone: covered && settings.microphone,
        drive: screen_share && settings.drive,
        live: screen_share && covered && settings.microphone && settings.live,
    }
}

fn stop_permissions_if_running(state: &AppState) -> Result<(), String> {
    let before = state.controller.snapshot()?;
    if !matches!(before.live.phase, live::LivePhase::Off | live::LivePhase::Failed) {
        stop_live_if_running(state)?;
    }
    if before.session_mode == "drive" {
        state.session.revoke_drive()?;
    }
    let _ = state.session.disconnect();
    Ok(())
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.snapshot()
}

#[tauri::command]
fn privacy_capture_policy(state: State<'_, AppState>) -> Result<privacy_policy::PrivacyCapturePolicy, String> {
    let snapshot = state.controller.snapshot()?;
    let connection = state
        .last_connection
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    Ok(privacy_policy::PrivacyCapturePolicy::inspect(
        connection.as_ref().map(|value| value.mode.as_str()),
        connection.as_ref().and_then(|value| value.private.as_deref()),
        snapshot.connected,
        snapshot.screen_shared,
        snapshot.model_sees_drawings,
    ))
}

#[tauri::command]
fn shortcut_settings_get(state: State<'_, AppState>) -> shortcuts::ShortcutSettings {
    state.shortcuts.current()
}

#[tauri::command]
fn save_shortcut_settings(
    state: State<'_, AppState>,
    settings: shortcuts::ShortcutSettings,
) -> Result<shortcuts::ShortcutSettings, String> {
    let settings = settings.normalize()?;
    let previous = state.shortcuts.current();
    hotkey::check_registration(&settings, &previous)?;
    state.shortcuts.save(settings)
}

#[tauri::command]
fn brain_settings_get(state: State<'_, AppState>) -> BrainRuntimeSettings {
    state.brain_settings.current()
}

fn requested_brain_url(state: &AppState) -> String {
    state
        .last_connection
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .map(|connection| connection.url.clone())
        .unwrap_or_else(|| DEFAULT_BRAIN_URL.into())
}

#[tauri::command]
fn brain_runtime_status_get(state: State<'_, AppState>) -> BrainRuntimeStatus {
    state.brain.runtime_status(&requested_brain_url(&state))
}

#[tauri::command]
fn restart_local_brain(state: State<'_, AppState>) -> Result<BrainRestartResult, String> {
    let url = requested_brain_url(&state);
    let before = state.brain.runtime_status(&url);
    if !state.brain_settings.current().auto_start || !before.can_restart {
        let _ = state
            .controller
            .log("brain_restart_manual_skipped", format!("state={:?}", before.state));
        return Ok(BrainRestartResult {
            restarted: false,
            status: before,
        });
    }
    let _ = state
        .controller
        .log("brain_restart_manual", "requested from system status");
    let restarted = restart_brain_for_runtime_settings(&state)?;
    let status = state.brain.runtime_status(&url);
    let _ = state.controller.log(
        if restarted {
            "brain_restart_manual_done"
        } else {
            "brain_restart_manual_not_restarted"
        },
        format!("state={:?}", status.state),
    );
    Ok(BrainRestartResult { restarted, status })
}

#[tauri::command]
fn startup_registration_get() -> Result<startup_registration::StartupRegistration, String> {
    startup_registration::status()
}

#[tauri::command]
fn set_startup_registration(enabled: bool) -> Result<startup_registration::StartupRegistration, String> {
    startup_registration::set_enabled(enabled)
}

#[tauri::command]
fn save_brain_settings(
    state: State<'_, AppState>,
    settings: BrainRuntimeSettings,
) -> Result<BrainRuntimeSettings, String> {
    let saved = state.brain_settings.save(settings)?;
    let _ = state
        .controller
        .log("brain_settings_saved", format!("auto_start={}", saved.auto_start));
    Ok(saved)
}

#[tauri::command]
fn content_settings_get(state: State<'_, AppState>) -> ContentSettings {
    state.content_settings.current()
}

#[tauri::command]
fn save_content_settings(state: State<'_, AppState>, settings: ContentSettings) -> Result<ContentSettings, String> {
    let previous = state.content_settings.current();
    let saved = state.content_settings.save(settings)?;
    if previous.memory_enabled != saved.memory_enabled {
        let text = if saved.memory_enabled {
            state.memory.context()
        } else {
            String::new()
        };
        if let Err(error) = state.session.set_memory(text) {
            let _ = state.controller.log("memory_sync_failed", error);
        }
    }
    if previous.app_notes_enabled != saved.app_notes_enabled {
        let _ = state.controller.log(
            "app_notes_apply_next_session",
            format!("enabled={}", saved.app_notes_enabled),
        );
    }
    let _ = state.controller.log(
        "content_settings_saved",
        format!(
            "memory_enabled={}; app_notes_enabled={}",
            saved.memory_enabled, saved.app_notes_enabled
        ),
    );
    Ok(saved)
}

#[tauri::command]
fn safety_settings_get(state: State<'_, AppState>) -> SafetySettings {
    state.safety_settings.current()
}

#[tauri::command]
fn save_safety_settings(state: State<'_, AppState>, settings: SafetySettings) -> Result<SafetySettings, String> {
    let previous = state.safety_settings.current();
    let saved = state.safety_settings.save(settings)?;
    if previous.countdown_s != saved.countdown_s {
        if let Err(error) = state.session.set_confirm_countdown(saved.countdown_s) {
            let _ = state.controller.log("confirm_countdown_sync_failed", error);
        }
    }
    if previous.confirm_risky != saved.confirm_risky {
        let _ = state.controller.log(
            "confirm_risky_apply_next_session",
            format!("enabled={}", saved.confirm_risky),
        );
    }
    let _ = state.controller.log(
        "safety_settings_saved",
        format!(
            "confirm_risky={}; countdown_s={}",
            saved.confirm_risky, saved.countdown_s
        ),
    );
    Ok(saved)
}

fn windows_version() -> String {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("cmd")
        .args(["/C", "ver"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("{} {}", std::env::consts::OS, std::env::consts::ARCH))
}

fn diagnostic_report_text(state: &AppState) -> Result<String, String> {
    let snapshot = state.controller.snapshot()?;
    let connection = state
        .last_connection
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    let planner = state.model_settings.selected();
    let planner_provider = planner
        .as_ref()
        .map(|choice| choice.provider.as_str())
        .unwrap_or("not configured");
    let planner_model = planner.as_ref().map(|choice| choice.model.as_str()).unwrap_or("");
    let planner_key = planner
        .as_ref()
        .map(|choice| {
            if model_credentials::has(choice.provider) {
                "saved"
            } else {
                "missing"
            }
        })
        .unwrap_or("missing");
    let live = state.live_settings.selected();
    let mode = connection
        .as_ref()
        .map(|value| value.mode.as_str())
        .unwrap_or("not connected");
    let capture = match connection.as_ref().and_then(|value| value.private.as_ref()) {
        Some(_) => "private app",
        None => "whole-screen",
    };
    let windows_version = windows_version();
    let facts = ReportFacts {
        app_version: env!("CARGO_PKG_VERSION"),
        windows_version: &windows_version,
        webview2_version: snapshot.webview2_version.as_deref(),
        mode,
        capture,
        connected: snapshot.connected,
        planner_provider,
        planner_model,
        planner_key,
        live_provider: provider_label(live),
        live_key: if live_credentials::has(live) {
            "saved"
        } else {
            "missing"
        },
        features: format!("{:?}", snapshot.features),
        tray_ready: snapshot.tray_ready,
        overlay_ready: snapshot.overlay_ready,
        hotkey_ready: snapshot.shortcuts_ready,
        audio_ready: snapshot.audio_status.is_none(),
        tasks_recorded: state.controller.history_list("").map(|items| items.len()).unwrap_or(0),
    };
    Ok(diagnostic_report::render(
        &facts,
        &diagnostic_report::read_log(&state.log_path),
    ))
}

#[tauri::command]
fn diagnostic_report_copy(state: State<'_, AppState>) -> Result<usize, String> {
    let report = diagnostic_report_text(&state)?;
    if !set_clipboard_text(&report) {
        return Err("Windows clipboard is busy; try again".into());
    }
    let _ = state
        .controller
        .log("diagnostic_report_copied", format!("bytes={}", report.len()));
    Ok(report.len())
}

#[tauri::command]
fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
fn memory_get(state: State<'_, AppState>) -> serde_json::Value {
    let settings = state.content_settings.current();
    serde_json::json!({
        "enabled": settings.memory_enabled,
        "contents": state.memory.contents(),
        "context": if settings.memory_enabled { state.memory.context() } else { String::new() },
        "warning": state.memory.warning(),
        "recipientScope": memory_store::disclosure_recipient(),
    })
}

#[tauri::command]
fn memory_clear(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    state.memory.clear()?;
    state.session.set_memory("")?;
    let _ = state.controller.log("memory_cleared", "local task memory removed");
    Ok(memory_get(state))
}

#[tauri::command]
fn app_notes_get(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let snapshot = state.app_notes.snapshot()?;
    Ok(serde_json::json!({
        "enabled": state.content_settings.current().app_notes_enabled,
        "apps": snapshot.apps,
        "recipientScope": app_notes::disclosure_recipient(),
    }))
}

#[tauri::command]
fn app_notes_add(state: State<'_, AppState>, app: String, note: String) -> Result<serde_json::Value, String> {
    let _ = state.app_notes.add(&app, &note)?;
    let _ = state
        .controller
        .log("app_note_added", "stored locally; applies on the next session");
    app_notes_get(state)
}

#[tauri::command]
fn app_notes_remove(state: State<'_, AppState>, app: String) -> Result<serde_json::Value, String> {
    let _ = state.app_notes.remove(&app)?;
    let _ = state
        .controller
        .log("app_notes_removed", "stored locally; applies on the next session");
    app_notes_get(state)
}

#[tauri::command]
fn app_notes_clear(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let _ = state.app_notes.clear()?;
    let _ = state.controller.log("app_notes_cleared", "all per-app notes removed");
    app_notes_get(state)
}

#[tauri::command]
fn onboarding_get(state: State<'_, AppState>) -> onboarding::OnboardingStatus {
    state.onboarding.status()
}

#[tauri::command]
fn onboarding_update(state: State<'_, AppState>, step: String) -> Result<onboarding::OnboardingStatus, String> {
    state.onboarding.save_step(&step)
}

#[tauri::command]
fn onboarding_complete(state: State<'_, AppState>) -> Result<onboarding::OnboardingStatus, String> {
    state.onboarding.complete()
}

#[tauri::command]
fn onboarding_reset(state: State<'_, AppState>) -> Result<onboarding::OnboardingStatus, String> {
    state.onboarding.reset()
}

#[tauri::command]
fn request_consent(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.request_consent()
}

#[tauri::command]
fn approve_consent(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let current = state.controller.snapshot()?;
    if current.disclosure_recipients.is_empty() {
        return Err("compute the current data recipients before approving".into());
    }
    consent_store::accept(&state.consent_path, &current.disclosure_recipients)?;
    let approved = state.controller.approve_consent()?;
    persist_consent_approval(&state, &approved)?;
    let snapshot = refresh_data_disclosure(&state, false)?;
    spawn_auto_connect(state.inner().clone(), DEFAULT_BRAIN_URL.into());
    Ok(snapshot)
}

fn persist_consent_approval(state: &AppState, approved: &AppSnapshot) -> Result<(), String> {
    let mut stored = permissions_store::load(&state.permissions_path);
    let was_configured = stored.configured;
    stored.configured = true;
    stored.screen_share = true;
    if !was_configured {
        stored.microphone = true;
        stored.drive = approved.drive_consented;
        stored.live = approved.live_consented;
    }
    permissions_store::save(&state.permissions_path, stored)?;
    Ok(())
}

#[tauri::command]
fn deny_consent(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let _ = stop_permissions_if_running(&state);
    let mut stored = permissions_store::load(&state.permissions_path);
    if stored.configured {
        stored.screen_share = false;
        let _ = permissions_store::save(&state.permissions_path, stored);
    } else {
        let _ = permissions_store::clear(&state.permissions_path);
    }
    state.controller.deny_consent()?;
    consent_store::clear(&state.consent_path)?;
    refresh_data_disclosure(&state, false)
}

#[tauri::command]
fn request_drive_consent(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.request_drive_consent()
}

#[tauri::command]
fn approve_drive_consent(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let snapshot = state.controller.approve_drive_consent()?;
    if snapshot.drive_consented {
        permissions_store::save(&state.permissions_path, snapshot.permissions)?;
    }
    Ok(snapshot)
}

#[tauri::command]
fn deny_drive_consent(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let revoke = state.session.revoke_drive();
    let denied = state.controller.deny_drive_consent();
    let mut settings = permissions_store::load(&state.permissions_path);
    if settings.configured {
        settings.drive = false;
        let _ = permissions_store::save(&state.permissions_path, settings);
    }
    let planner = state.model_settings.selected().map(|choice| choice.provider);
    {
        let mut connection = state.last_connection.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(connection) = connection.as_mut() {
            *connection = apply_effective_planner_mode(planner, connection.clone());
            if connection.mode == "drive" {
                connection.mode = "dry-run".into();
            }
        }
    }
    match (revoke, denied) {
        (Err(error), _) => Err(format!(
            "Drive consent was revoked, but stopping the active Drive session failed: {error}"
        )),
        (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(_)) => state.controller.snapshot(),
    }
}

#[tauri::command]
fn history_list(state: State<'_, AppState>, query: String) -> Result<Vec<TaskRecord>, String> {
    state.controller.require_feature(|features| features.history_v2)?;
    state.controller.history_list(query)
}

#[tauri::command]
fn history_replay(state: State<'_, AppState>, task_id: String) -> Result<ReplayRequest, String> {
    state.controller.require_feature(|features| features.history_v2)?;
    let request = state.controller.history_replay(task_id)?;
    if !state.controller.snapshot()?.connected {
        return Err("connect to a Dry-run session before replaying".into());
    }
    state.session.submit_replay(&request.text)?;
    Ok(request)
}

#[tauri::command]
fn history_log(state: State<'_, AppState>, task_id: String) -> Result<String, String> {
    state.controller.require_feature(|features| features.history_v2)?;
    state.controller.history_log(task_id)
}

fn start_live_request(state: &AppState) -> Result<AppSnapshot, String> {
    state.controller.require_feature(|features| features.live_duplex)?;
    if planner_is_demo(state) {
        return Err("Demo is offline and cannot start Live; choose a real planner and Live provider first".into());
    }
    if state.stt_settings.current().blocks_live() {
        return Err(
            "Live streams your voice to its provider and cannot run while on-device speech input is selected".into(),
        );
    }
    let disclosure = refresh_data_disclosure(state, true)?;
    if !disclosure.consented {
        let _ = state.session.disconnect();
        let _ = state.controller.request_consent();
        return Err("approve the updated data recipients before starting Live".into());
    }
    if !disclosure.connected {
        return Err("connect to a brain first".into());
    }
    if !disclosure.permissions.microphone {
        return Err("enable microphone access in Permission settings before starting Live".into());
    }
    let provider = state.live_settings.selected();
    if !live_credentials::has(provider) {
        return Err(format!(
            "configure the {} API key in Models before starting Live",
            provider_label(provider)
        ));
    }
    let snapshot = state.controller.live_start()?;
    let spec = provider.brain_spec().to_string();
    if live_start_reaches_session(&snapshot)
        && let Err(error) = state.session.live_start(Some(spec), snapshot.live.generation)
    {
        let _ = state.controller.live_disconnected(error.clone());
        return Err(error);
    }
    Ok(snapshot)
}

#[tauri::command]
fn live_start(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    start_live_request(&state)
}

fn live_start_reaches_session(snapshot: &AppSnapshot) -> bool {
    snapshot.live_consented
}

fn live_stop_reaches_session(previous: &AppSnapshot) -> bool {
    !matches!(
        previous.live.phase,
        live::LivePhase::AwaitingConsent | live::LivePhase::Off | live::LivePhase::Failed
    )
}

#[tauri::command]
fn live_consent(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.require_feature(|features| features.live_duplex)?;
    if planner_is_demo(&state) {
        return Err("Demo is offline and cannot start Live; choose a real planner and Live provider first".into());
    }
    if state.stt_settings.current().blocks_live() {
        return Err(
            "Live streams your voice to its provider and cannot run while on-device speech input is selected".into(),
        );
    }
    let disclosure = refresh_data_disclosure(&state, true)?;
    if !disclosure.consented {
        let _ = state.session.disconnect();
        let _ = state.controller.request_consent();
        return Err("approve the updated data recipients before starting Live".into());
    }
    if !disclosure.connected {
        return Err("connect to a brain first".into());
    }
    if !disclosure.permissions.microphone {
        return Err("enable microphone access in Permission settings before starting Live".into());
    }
    let provider = state.live_settings.selected();
    if !live_credentials::has(provider) {
        return Err(format!(
            "configure the {} API key in Models before starting Live",
            provider_label(provider)
        ));
    }
    let snapshot = state.controller.live_consent()?;
    if snapshot.live_consented {
        let mut settings = permissions_store::load(&state.permissions_path);
        if !settings.configured {
            settings = snapshot.permissions;
        }
        settings.configured = true;
        settings.live = true;
        settings.microphone = true;
        settings.screen_share = snapshot.screen_shared;
        settings.drive = snapshot.drive_consented;
        let _ = permissions_store::save(&state.permissions_path, settings);
    }
    if let Err(error) = state
        .session
        .live_start(Some(provider.brain_spec().to_string()), snapshot.live.generation)
    {
        let _ = state.controller.live_disconnected(error.clone());
        return Err(error);
    }
    Ok(snapshot)
}

#[tauri::command]
fn live_stop(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.require_feature(|features| features.live_duplex)?;
    let before = state.controller.snapshot()?;
    let snapshot = state.controller.live_stop()?;
    let mut settings = permissions_store::load(&state.permissions_path);
    let mut snapshot = snapshot;
    if settings.configured {
        settings.live = false;
        let _ = permissions_store::save(&state.permissions_path, settings);
        snapshot = apply_persisted_permissions(&state)?;
    }
    if live_stop_reaches_session(&before) {
        let _ = state.session.live_stop(snapshot.live.generation);
    }
    Ok(snapshot)
}

#[tauri::command]
fn permissions_get(state: State<'_, AppState>) -> permissions_store::PermissionSettings {
    permissions_store::load(&state.permissions_path)
}

#[tauri::command]
fn save_permissions(
    state: State<'_, AppState>,
    mut settings: permissions_store::PermissionSettings,
) -> Result<AppSnapshot, String> {
    settings.configured = true;
    let current = state.controller.snapshot()?;
    let recipients = current_disclosure_recipients(&state, settings.live)?;
    let accepted = consent_store::accepted_recipients(&state.consent_path);
    let covered = consent_store::covers(&accepted, &recipients);
    if !covered && (settings.screen_share || settings.microphone || settings.drive || settings.live) {
        let _ = state
            .controller
            .set_disclosure(recipients.clone(), accepted.clone(), covered);
        return Err("confirm the current data recipients before enabling persistent permissions".into());
    }
    let effective = effective_permissions(settings, covered);
    if !effective.live {
        let _ = stop_live_if_running(&state);
    }
    if !effective.drive && current.session_mode == "drive" {
        state.session.revoke_drive()?;
    }
    if !effective.screen_share {
        let _ = state.session.disconnect();
    }
    permissions_store::save(&state.permissions_path, settings)?;
    let snapshot = state
        .controller
        .set_permissions(settings, covered, recipients, accepted)?;
    if !effective.screen_share || !effective.drive {
        let mut connection = state.last_connection.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(connection) = connection.as_mut() {
            if connection.mode == "drive" {
                connection.mode = "dry-run".into();
            }
        }
    }
    Ok(snapshot)
}

#[tauri::command]
fn set_speech_settings(state: State<'_, AppState>, settings: SpeechSettings) -> Result<AppSnapshot, String> {
    let before = state.controller.snapshot()?;
    state.controller.set_speech_settings(settings)?;
    let snapshot = refresh_data_disclosure(&state, live_mode_active(&before))?;
    if !snapshot.consented {
        let _ = state.session.disconnect();
    }
    Ok(snapshot)
}

#[tauri::command]
fn set_speech_api_key(state: State<'_, AppState>, api_key: String) -> Result<AppSnapshot, String> {
    state.controller.set_speech_api_key(api_key)
}

#[tauri::command]
fn clear_speech_api_key(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.clear_speech_api_key()
}

#[tauri::command]
fn speech_test(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.speech_test()
}

#[tauri::command]
fn speech_stop(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.speech_stop()
}

#[tauri::command]
fn live_key_status() -> LiveKeyStatus {
    live_credentials::status()
}

#[tauri::command]
fn microphone_settings_get() -> Result<audio_win::microphone::MicrophoneSnapshot, String> {
    audio_win::current_microphone_snapshot()
}

#[tauri::command]
fn capability_readiness_get() -> capability_readiness::CapabilityReadinessUi {
    capability_readiness::inspect()
}

#[tauri::command]
fn open_sound_settings() -> Result<(), String> {
    std::process::Command::new("explorer.exe")
        .arg("ms-settings:sound")
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not open Windows sound settings: {error}"))
}

#[tauri::command]
fn save_microphone_selection(
    state: State<'_, AppState>,
    device_id: Option<String>,
) -> Result<audio_win::microphone::MicrophoneSnapshot, String> {
    let settings = audio_win::microphone::MicrophoneSettings::load(audio_win::microphone::default_path());
    let previous = settings.selected_id();
    let selected = settings.select(device_id.as_deref())?;
    if let Err(error) = state.controller.select_microphone(selected.clone()) {
        let _ = settings.select(previous.as_deref());
        return Err(error);
    }
    let _ = state.controller.log(
        "microphone_selection_saved",
        if selected.is_some() {
            "system_default=false"
        } else {
            "system_default=true"
        },
    );
    audio_win::microphone_snapshot(&settings)
}

fn model_settings_status(state: &AppState) -> ModelSettingsStatus {
    let configured = state.model_settings.selected();
    let choice = configured.clone().unwrap_or(ModelChoice {
        provider: ModelProvider::default(),
        model: ModelProvider::default().default_model().into(),
    });
    let keys = model_credentials::status();
    let providers = ModelProvider::ALL
        .into_iter()
        .map(|provider| ModelProviderStatus {
            id: provider.as_str().into(),
            default_model: provider.default_model().into(),
            key_environment: provider.key_environment().map(str::to_string),
            requires_key: provider.key_environment().is_some(),
            configured_key: match provider {
                ModelProvider::OpenRouter => keys.openrouter,
                ModelProvider::OpenAi => keys.openai,
                ModelProvider::Anthropic => keys.anthropic,
                ModelProvider::Gemini => keys.gemini,
                ModelProvider::DeepSeek => keys.deepseek,
                ModelProvider::ChatGpt => true,
                ModelProvider::Local => keys.local,
                ModelProvider::Magpie => true,
                ModelProvider::Demo => true,
            },
        })
        .collect();
    ModelSettingsStatus {
        provider: choice.provider.as_str().into(),
        model: choice.model,
        configured: configured.is_some(),
        providers,
    }
}

#[tauri::command]
fn model_settings_get(state: State<'_, AppState>) -> ModelSettingsStatus {
    model_settings_status(&state)
}

#[tauri::command]
async fn model_readiness_check(provider: String, model: String) -> Result<ModelAvailabilityReport, String> {
    let provider = ModelProvider::parse(&provider)?;
    let model = model.trim().to_string();
    if model.len() > 256 || model.chars().any(char::is_control) {
        return Err("model must be at most 256 characters and cannot contain control characters".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let ollama = (provider == ModelProvider::Local).then(model_readiness::discover_ollama);
        let chatgpt_probe = if provider == ModelProvider::ChatGpt {
            match parity_integration::find_codex() {
                None => ChatGptPlanProbe::CliMissing,
                Some(path) if chatgpt_plan::probe_status(&path, true).usable => ChatGptPlanProbe::Supported,
                Some(_) => ChatGptPlanProbe::SignedOut,
            }
        } else {
            ChatGptPlanProbe::NotChecked
        };
        let readiness = model_readiness::assess_model_readiness(
            provider.as_str(),
            &model,
            model_credentials::has(provider),
            ollama.as_ref(),
            chatgpt_probe,
        );
        ModelAvailabilityReport { readiness, ollama }
    })
    .await
    .map_err(|error| format!("could not check model availability: {error}"))
}

#[tauri::command]
fn save_model_settings(
    state: State<'_, AppState>,
    provider: String,
    model: String,
) -> Result<ModelSettingsStatus, String> {
    let parsed = ModelProvider::parse(&provider)?;
    if parsed == ModelProvider::Demo {
        stop_live_if_running(&state)?;
    }
    let choice = state.model_settings.select(&provider, &model)?;
    let _ = state.controller.log(
        "model_selected",
        format!("provider={}; model={}", choice.provider.as_str(), choice.model),
    );
    if let Err(error) = restart_brain_for_runtime_settings(&state) {
        let _ = state.controller.log("model_reload_failed", error);
    }
    Ok(model_settings_status(&state))
}

#[tauri::command]
fn save_model_key(
    state: State<'_, AppState>,
    provider: String,
    api_key: String,
) -> Result<ModelSettingsStatus, String> {
    let provider = ModelProvider::parse(&provider)?;
    model_credentials::save(provider, &api_key)?;
    let _ = state
        .controller
        .log("model_key_saved", format!("provider={}", provider.as_str()));
    if let Err(error) = restart_brain_for_runtime_settings(&state) {
        let _ = state.controller.log("model_key_reload_failed", error);
    }
    Ok(model_settings_status(&state))
}

#[tauri::command]
async fn verify_model_key(provider: String, api_key: String) -> Result<key_verification::KeyCheckVerdict, String> {
    let provider = ModelProvider::parse(&provider)?;
    tauri::async_runtime::spawn_blocking(move || key_verification::verify(provider, &api_key))
        .await
        .map_err(|error| format!("could not check the API key: {error}"))?
}

#[tauri::command]
fn clear_model_key(state: State<'_, AppState>, provider: String) -> Result<ModelSettingsStatus, String> {
    let provider = ModelProvider::parse(&provider)?;
    model_credentials::clear(provider)?;
    let _ = state
        .controller
        .log("model_key_cleared", format!("provider={}", provider.as_str()));
    if let Err(error) = restart_brain_for_runtime_settings(&state) {
        let _ = state.controller.log("model_key_reload_failed", error);
    }
    Ok(model_settings_status(&state))
}

fn stop_voice_input_for_runtime_change(state: &AppState) -> Result<(), String> {
    state.controller.set_hotkey(false)?;
    stop_live_if_running(state)
}

#[tauri::command]
fn stt_settings_get(state: State<'_, AppState>) -> SttSettingsStatus {
    SttSettingsStatus::for_settings(state.stt_settings.current(), state.local_stt.snapshot())
}

#[tauri::command]
fn save_stt_settings(state: State<'_, AppState>, settings: SttSettings) -> Result<SttSettingsStatus, String> {
    let requested = settings.normalize()?;
    if requested.mode == SttMode::Local {
        let local = state.local_stt.snapshot();
        let installed = local
            .models
            .iter()
            .any(|model| model.spec == requested.local_model && model.state == local_stt::LocalModelState::Ready);
        if !local.available || !installed {
            return Err("download and verify the selected on-device speech model first".into());
        }
    }
    let before = state.stt_settings.current();
    if requested != before {
        stop_voice_input_for_runtime_change(&state)?;
        let saved = state.stt_settings.save(requested)?;
        let _ = state.controller.log(
            "stt_settings_saved",
            format!(
                "mode={}; provider={}; language={}",
                match saved.mode {
                    SttMode::Off => "off",
                    SttMode::Cloud => "cloud",
                    SttMode::Local => "local",
                },
                saved.provider.as_str(),
                if saved.language.is_empty() {
                    "auto"
                } else {
                    &saved.language
                }
            ),
        );
        if let Err(error) = restart_brain_for_runtime_settings(&state) {
            let _ = state.controller.log("stt_runtime_reload_failed", error.clone());
            return Err(error);
        }
    }
    Ok(SttSettingsStatus::for_settings(
        state.stt_settings.current(),
        state.local_stt.snapshot(),
    ))
}

#[tauri::command]
fn save_stt_api_key(state: State<'_, AppState>, provider: String, api_key: String) -> Result<SttKeyStatus, String> {
    let provider = SttProvider::parse(&provider)?;
    stt_credentials::save(provider, &api_key)?;
    let _ = state
        .controller
        .log("stt_key_saved", format!("provider={}", provider.as_str()));
    if state.stt_settings.current().cloud_provider() == Some(provider) {
        stop_voice_input_for_runtime_change(&state)?;
        if let Err(error) = restart_brain_for_runtime_settings(&state) {
            let _ = state.controller.log("stt_key_reload_failed", error.clone());
            return Err(error);
        }
    }
    Ok(stt_credentials::status())
}

#[tauri::command]
fn clear_stt_api_key(state: State<'_, AppState>, provider: String) -> Result<SttKeyStatus, String> {
    let provider = SttProvider::parse(&provider)?;
    stt_credentials::clear(provider)?;
    let _ = state
        .controller
        .log("stt_key_cleared", format!("provider={}", provider.as_str()));
    if state.stt_settings.current().cloud_provider() == Some(provider) {
        stop_voice_input_for_runtime_change(&state)?;
        if let Err(error) = restart_brain_for_runtime_settings(&state) {
            let _ = state.controller.log("stt_key_reload_failed", error.clone());
            return Err(error);
        }
    }
    Ok(stt_credentials::status())
}

#[tauri::command]
fn local_speech_models_get(state: State<'_, AppState>) -> local_stt::LocalSpeechSnapshot {
    state.local_stt.snapshot()
}

#[tauri::command]
fn install_local_speech_model(
    state: State<'_, AppState>,
    spec: String,
) -> Result<local_stt::LocalSpeechSnapshot, String> {
    let snapshot = state.local_stt.install(&spec)?;
    let _ = state
        .controller
        .log("local_stt_install_started", format!("model={spec}"));
    Ok(snapshot)
}

#[tauri::command]
fn cancel_local_speech_model(state: State<'_, AppState>) -> local_stt::LocalSpeechSnapshot {
    let snapshot = state.local_stt.cancel();
    let _ = state.controller.log("local_stt_install_cancelled", "cancelled=1");
    snapshot
}

#[tauri::command]
fn remove_local_speech_model(
    state: State<'_, AppState>,
    spec: String,
) -> Result<local_stt::LocalSpeechSnapshot, String> {
    let current = state.stt_settings.current();
    if current.mode == SttMode::Local && current.local_model == spec {
        stop_voice_input_for_runtime_change(&state)?;
        let next = SttSettings {
            mode: SttMode::Off,
            ..current
        };
        state.stt_settings.save(next)?;
        restart_brain_for_runtime_settings(&state)?;
    }
    let snapshot = state.local_stt.remove(&spec)?;
    let _ = state.controller.log("local_stt_model_removed", format!("model={spec}"));
    Ok(snapshot)
}

#[tauri::command]
fn save_live_key(state: State<'_, AppState>, provider: String, api_key: String) -> Result<LiveKeyStatus, String> {
    let provider = LiveProvider::parse(&provider)?;
    live_credentials::save(provider, &api_key)?;
    let _ = state
        .controller
        .log("live_key_saved", format!("provider={}", provider.as_str()));
    if let Err(error) = restart_brain_for_runtime_settings(&state) {
        let _ = state.controller.log("live_key_reload_failed", error);
    }
    Ok(live_credentials::status())
}

#[tauri::command]
fn clear_live_key(state: State<'_, AppState>, provider: String) -> Result<LiveKeyStatus, String> {
    let provider = LiveProvider::parse(&provider)?;
    if state.live_settings.selected() == provider {
        stop_live_if_running(&state)?;
    }
    live_credentials::clear(provider)?;
    let _ = state
        .controller
        .log("live_key_cleared", format!("provider={}", provider.as_str()));
    if let Err(error) = restart_brain_for_runtime_settings(&state) {
        let _ = state.controller.log("live_key_reload_failed", error);
    }
    Ok(live_credentials::status())
}

#[tauri::command]
fn live_provider_get(state: State<'_, AppState>) -> String {
    state.live_settings.selected().as_str().to_string()
}

#[tauri::command]
fn select_live_provider(state: State<'_, AppState>, provider: String) -> Result<String, String> {
    let provider = LiveProvider::parse(&provider)?;
    stop_live_if_running(&state)?;
    let selected = state.live_settings.select(provider)?;
    let _ = state
        .controller
        .log("live_provider_selected", format!("provider={}", selected.as_str()));
    let snapshot = refresh_data_disclosure(&state, false)?;
    if !snapshot.consented {
        let _ = state.session.disconnect();
    }
    Ok(selected.as_str().to_string())
}

#[cfg(windows)]
#[tauri::command]
fn magpie_models(gateway: String) -> Result<model_service::MagpieModels, String> {
    model_service::inspect(&gateway)
}

#[cfg(windows)]
#[tauri::command]
fn configure_magpie(
    state: State<'_, AppState>,
    gateway: String,
    model: String,
) -> Result<model_service::MagpieConfiguration, String> {
    let mut configured = model_service::configure(&gateway, &model)?;
    let choice = state
        .model_settings
        .select(ModelProvider::Magpie.as_str(), &configured.model)?;
    let _ = state.controller.log(
        "model_selected",
        format!("provider={}; model={}", choice.provider.as_str(), choice.model),
    );
    match restart_brain_for_runtime_settings(&state) {
        Ok(applied) => configured.restart_required = !applied,
        Err(error) => {
            return Err(format!(
                "Magpie was saved, but restarting the local brain failed: {error}"
            ));
        }
    }
    Ok(configured)
}

fn connect_session_request(
    state: &AppState,
    url: String,
    mode: String,
    private: Option<String>,
) -> Result<AppSnapshot, String> {
    let snapshot = state.controller.snapshot()?;
    if !snapshot.consented {
        return Err("approve screen and microphone access first".into());
    }
    let planner = state.model_settings.selected().map(|choice| choice.provider);
    let mode = effective_planner_mode(planner, &mode);
    if mode == "drive" && !snapshot.drive_consented {
        return Err("approve Drive control separately before connecting".into());
    }
    if mode == "drive" {
        let readiness = capability_readiness::inspect();
        if let Some(reason) = capability_readiness::drive_block_reason(&readiness) {
            return Err(reason.into());
        }
    }
    let private = private
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    if mode == "background" && private.is_none() {
        return Err("Background mode needs a target application".into());
    }
    let resume_live = if planner != Some(ModelProvider::Demo) && should_resume_live(&snapshot) {
        let provider = state.live_settings.selected();
        if !live_credentials::has(provider) {
            return Err(format!(
                "configure the {} API key in Models before switching modes with Live on",
                provider_label(provider)
            ));
        }
        Some(provider.brain_spec().to_string())
    } else {
        None
    };
    connect_requested(state, ConnectionSettings { url, mode, private }, resume_live)?;
    state.controller.snapshot()
}

#[tauri::command]
fn connect_session(
    state: State<'_, AppState>,
    url: String,
    mode: String,
    private: Option<String>,
) -> Result<AppSnapshot, String> {
    connect_session_request(&state, url, mode, private)
}

fn live_mode_active(snapshot: &AppSnapshot) -> bool {
    !matches!(
        snapshot.live.phase,
        live::LivePhase::Off | live::LivePhase::Failed | live::LivePhase::Stopping
    )
}

fn should_resume_live(snapshot: &AppSnapshot) -> bool {
    live_mode_active(snapshot) && snapshot.live_consented
}

#[tauri::command]
fn submit_text(state: State<'_, AppState>, text: String) -> Result<(), String> {
    let snapshot = state.controller.snapshot()?;
    if !snapshot.connected {
        return Err("not connected".into());
    }
    if !snapshot.consented || !snapshot.screen_shared {
        return Err("screen sharing was not approved".into());
    }
    state.session.submit(text)?;
    let _ = state.controller.clear_session_error();
    Ok(())
}

fn confirmation_returns_to_target(
    answer_insert: runtime::AnswerInsertUi,
    pending_id: Option<&str>,
    requested_id: &str,
    approved: bool,
) -> bool {
    approved && answer_insert == runtime::AnswerInsertUi::Inserting && pending_id == Some(requested_id)
}

/// Whether the keyboard has to be given back to the target app before
/// the confirmation is answered.
///
/// In Drive mode the keys go to whatever window is in front. The Freefall
/// window is in front while the user reads the card, so the keyboard has
/// to go back to the app the agent works in *before* the yes reaches the
/// brain: the brain sends the approved line as soon as it hears the yes,
/// and the first characters would go to Freefall's own window.
fn returns_the_keyboard_before_answering(approved: bool) -> bool {
    approved
}

#[tauri::command]
fn confirm_task(app: AppHandle, state: State<'_, AppState>, id: String, approved: bool) -> Result<(), String> {
    let snapshot = state.controller.snapshot()?;
    let pending_id = snapshot.pending_confirm.as_ref().map(|prompt| prompt.id.as_str());
    if !confirmation_returns_to_target(snapshot.answer_insert, pending_id, &id, approved) {
        // The Freefall window was in front while the user read the card.
        // In Drive mode the agent's next keys go to whatever is in front,
        // so give the keyboard back to the app it came from. This has to
        // happen before the reply: the brain sends the approved line as
        // soon as it hears the yes, and the keys would go to Freefall's
        // own window if it were still in front.
        if returns_the_keyboard_before_answering(approved) {
            return_given_keyboard(&app, &state);
        }
        state.session.confirm(id, approved)?;
        return Ok(());
    }
    let window = app.get_webview_window("main").ok_or("Freefall window is unavailable")?;
    window
        .hide()
        .map_err(|error| format!("could not return focus to the target app: {error}"))?;
    let session = state.session.clone();
    let controller = state.controller.clone();
    let retry_app = app.clone();
    thread::Builder::new()
        .name("freefall-insert-confirm".into())
        .spawn(move || {
            thread::sleep(Duration::from_millis(350));
            if let Err(error) = session.confirm(id, true) {
                let _ = controller.log("answer_insert_confirm_failed", "session_queue_unavailable");
                let _ = controller.answer_insert_state(runtime::AnswerInsertUi::Failed);
                let state = retry_app.state::<AppState>();
                let _ = show_main_window(&retry_app, &state, false);
                let _ = controller.session_status(true, Some(error));
            }
        })
        .map_err(|error| format!("could not schedule the insert confirmation: {error}"))?;
    Ok(())
}

/// Give the keyboard back to the app that had it before Freefall took it.
/// The Freefall window stays visible: only the keyboard moves, so the
/// user can still see what happened.
fn return_given_keyboard(app: &AppHandle, state: &AppState) {
    let own = app
        .get_webview_window("main")
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize);
    if state.focus.restore(own) {
        let _ = state.controller.log("focus_returned", "approved_confirmation");
    } else {
        let _ = state.controller.log("focus_return_failed", "no_window_to_restore");
    }
}

fn stop_active_work(
    controller: &runtime::ControllerClient,
    session: &session::SessionClient,
) -> Result<AppSnapshot, String> {
    controller.live_stop()?;
    let snapshot = controller.cancel_work()?;
    session.stop()?;
    Ok(snapshot)
}

#[tauri::command]
fn stop_task(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    stop_active_work(&state.controller, &state.session)
}

#[tauri::command]
async fn minimize_to_orb(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>().inner().clone();
        compact_orb::show(&app, &state)
    })
    .await
    .map_err(|error| format!("floating orb task failed: {error}"))?
}

#[tauri::command]
fn orb_start_drag(app: AppHandle) -> Result<(), String> {
    compact_orb::start_drag(&app)
}

#[tauri::command]
async fn orb_context_menu(app: AppHandle, labels: compact_orb::OrbMenuLabels) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || compact_orb::show_context_menu(&app, labels))
        .await
        .map_err(|error| format!("floating orb menu task failed: {error}"))?
}

#[tauri::command]
async fn orb_toggle_voice(app: AppHandle) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>().inner().clone();
        compact_orb::toggle_voice(&app, &state)
    })
    .await
    .map_err(|error| format!("floating orb voice task failed: {error}"))?
}

#[tauri::command]
async fn orb_select_mode(app: AppHandle, mode: String) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>().inner().clone();
        compact_orb::select_mode(&app, &state, &mode)
    })
    .await
    .map_err(|error| format!("floating orb mode task failed: {error}"))?
}

#[tauri::command]
async fn orb_toggle_live(app: AppHandle) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>().inner().clone();
        compact_orb::toggle_live(&app, &state)
    })
    .await
    .map_err(|error| format!("floating orb Live task failed: {error}"))?
}

#[tauri::command]
async fn orb_stop(app: AppHandle) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>().inner().clone();
        compact_orb::stop(&app, &state)
    })
    .await
    .map_err(|error| format!("floating orb stop task failed: {error}"))?
}

#[tauri::command]
async fn orb_restore_main(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>().inner().clone();
        compact_orb::restore_main(&app, &state)
    })
    .await
    .map_err(|error| format!("floating orb restore task failed: {error}"))?
}

#[tauri::command]
async fn orb_quit(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>().inner().clone();
        compact_orb::quit(&app, &state)
    })
    .await
    .map_err(|error| format!("floating orb quit task failed: {error}"))?
}

#[tauri::command]
fn dismiss_current_answer(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.dismiss_current_answer()
}

#[tauri::command]
fn insert_current_answer(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let snapshot = state.controller.snapshot()?;
    let answer = snapshot.current_answer.as_deref().ok_or("there is no current answer")?;
    if !snapshot.connected || !snapshot.consented || !snapshot.screen_shared {
        return Err("connect and allow sharing before inserting".into());
    }
    if snapshot.pending_confirm.is_some()
        || snapshot
            .current_task
            .as_ref()
            .is_some_and(|task| matches!(task.state.as_str(), "active" | "queued"))
    {
        return Err("wait for the current task or confirmation to finish before inserting".into());
    }
    let text = freefall_client_core::answer::for_insert(answer).ok_or("there is nothing safe to insert")?;
    let window = app.get_webview_window("main").ok_or("Freefall window is unavailable")?;
    let watch_app = app.clone();
    let watch_controller = state.controller.clone();
    if let Err(error) = thread::Builder::new()
        .name("freefall-insert-result".into())
        .spawn(move || watch_insert_result(watch_app, watch_controller))
    {
        return Err(format!("could not watch the insert result: {error}"));
    }
    state
        .controller
        .answer_insert_state(runtime::AnswerInsertUi::Inserting)?;
    if let Err(error) = window.hide() {
        let _ = state.controller.answer_insert_state(runtime::AnswerInsertUi::Failed);
        return Err(format!("could not return focus to the target app: {error}"));
    }
    let session = state.session.clone();
    let controller = state.controller.clone();
    if let Err(error) = thread::Builder::new()
        .name("freefall-insert-answer".into())
        .spawn(move || {
            thread::sleep(Duration::from_millis(350));
            if session.insert_answer(text).is_err() {
                let _ = controller.log("answer_insert_failed", "session_queue_unavailable");
                let _ = controller.answer_insert_state(runtime::AnswerInsertUi::Failed);
            }
        })
    {
        let _ = state.controller.answer_insert_state(runtime::AnswerInsertUi::Failed);
        let _ = show_main_window(&app, &state, false);
        return Err(format!("could not schedule insert: {error}"));
    }
    state.controller.snapshot()
}

fn watch_insert_result(app: AppHandle, controller: ControllerClient) {
    let started = Instant::now();
    let mut inserting = false;
    let mut shown_confirmation = None;
    loop {
        let snapshot = match controller.snapshot() {
            Ok(snapshot) => snapshot,
            Err(_) => return,
        };
        if snapshot.answer_insert == runtime::AnswerInsertUi::Inserting {
            inserting = true;
            if let Some(prompt) = snapshot.pending_confirm.as_ref()
                && shown_confirmation.as_deref() != Some(prompt.id.as_str())
            {
                let state = app.state::<AppState>();
                let _ = show_main_window(&app, &state, false);
                let _ = controller.log("answer_insert_confirmation_shown", "returned_to_confirm");
                shown_confirmation = Some(prompt.id.clone());
            }
        } else if inserting {
            if snapshot.pending_confirm.is_some()
                || matches!(
                    snapshot.answer_insert,
                    runtime::AnswerInsertUi::Planned | runtime::AnswerInsertUi::Failed
                )
            {
                let _ = controller.log("answer_insert_result_shown", "needs_user_or_failed");
                let state = app.state::<AppState>();
                let _ = show_main_window(&app, &state, false);
            }
            return;
        } else if started.elapsed() > Duration::from_secs(2) {
            return;
        }
        if started.elapsed() > Duration::from_secs(40) {
            if inserting {
                let _ = controller.answer_insert_state(runtime::AnswerInsertUi::Failed);
                let _ = controller.log("answer_insert_result_shown", "timed_out");
                let state = app.state::<AppState>();
                let _ = show_main_window(&app, &state, false);
            }
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[tauri::command]
fn set_model_sees_drawings(state: State<'_, AppState>, visible: bool) -> Result<AppSnapshot, String> {
    state.controller.require_feature(|features| features.rich_overlay)?;
    state.controller.set_drawing_visibility(visible)
}

#[tauri::command]
fn clear_overlay(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.controller.require_feature(|features| features.rich_overlay)?;
    overlay_native::clear();
    let _ = state.session.draw_event("cleared", Vec::new());
    let _ = state.controller.log("overlay_local_action", "cleared:user");
    state.controller.snapshot()
}

#[tauri::command]
fn pause_overlay(state: State<'_, AppState>, paused: bool) -> Result<AppSnapshot, String> {
    state.controller.require_feature(|features| features.rich_overlay)?;
    if overlay_native::set_paused(paused)? {
        let kind = if paused { "paused" } else { "resumed" };
        let _ = state.session.draw_event(kind, Vec::new());
        let _ = state.controller.log("overlay_local_action", format!("{kind}:user"));
    }
    state.controller.snapshot()
}

#[tauri::command]
fn save_overlay_annotations(state: State<'_, AppState>) -> Result<usize, String> {
    state.controller.require_feature(|features| features.rich_overlay)?;
    let saved = overlay_native::saved_snapshot()?;
    let count = annotation_store::save(&state.annotation_path, &saved)?;
    let _ = state
        .controller
        .log("overlay_annotations_saved", format!("items={count}"));
    Ok(count)
}

#[tauri::command]
fn restore_overlay_annotations(state: State<'_, AppState>) -> Result<usize, String> {
    state.controller.require_feature(|features| features.rich_overlay)?;
    let saved = annotation_store::load(&state.annotation_path)?;
    let count = overlay_native::restore_saved(&saved)?;
    let _ = state.session.draw_event("restored", Vec::new());
    let _ = state
        .controller
        .log("overlay_annotations_restored", format!("items={count}"));
    Ok(count)
}

#[tauri::command]
fn clear_saved_overlay_annotations(state: State<'_, AppState>) -> Result<bool, String> {
    state.controller.require_feature(|features| features.rich_overlay)?;
    let cleared = annotation_store::clear(&state.annotation_path)?;
    if cleared {
        let _ = state.controller.log("overlay_annotations_cleared_saved", "user");
    }
    Ok(cleared)
}

#[tauri::command]
fn lesson_previous(state: State<'_, AppState>) -> Result<(), String> {
    state.controller.require_feature(|features| features.rich_overlay)?;
    state.session.lesson_previous()
}

#[tauri::command]
fn lesson_next(state: State<'_, AppState>) -> Result<(), String> {
    state.controller.require_feature(|features| features.rich_overlay)?;
    state.session.lesson_next()
}

#[tauri::command]
fn poc_report(state: State<'_, AppState>, name: String, passed: bool, detail: String) -> Result<(), String> {
    state.controller.log(
        if passed { "poc_check_passed" } else { "poc_check_failed" },
        format!("{name}: {detail}"),
    )
}

#[tauri::command]
fn finish_poc(app: AppHandle, state: State<'_, AppState>, code: i32) {
    let _ = state.controller.log("poc_finish", format!("code={code}"));
    app.exit(code);
}

fn show_main_window(app: &AppHandle, state: &AppState, autotest: bool) -> tauri::Result<()> {
    compact_orb::hide_for_main(app, state);
    if let Some(window) = app.get_webview_window("main") {
        // Remember the app the keyboard was in, so a Drive approval can
        // give it back (the agent's next `type` must not land here).
        state.focus.remember(window.hwnd().ok().map(|h| h.0 as isize));
        let _ = window.unminimize();
        window.show()?;
        window.set_focus()?;
        return Ok(());
    }
    let url = if autotest {
        WebviewUrl::App("index.html?autotest=1".into())
    } else {
        WebviewUrl::App("index.html".into())
    };
    WebviewWindowBuilder::new(app, "main", url)
        .title("Freefall")
        .inner_size(900.0, 680.0)
        .min_inner_size(640.0, 520.0)
        .build()?;
    let _ = state
        .controller
        .log("window_created", format!("autotest={autotest}; created_on_demand=true"));
    Ok(())
}

fn request_show_orb(app: &AppHandle) {
    let handle = app.clone();
    let _ = thread::Builder::new().name("freefall-orb-show".into()).spawn(move || {
        let state = handle.state::<AppState>().inner().clone();
        if let Err(error) = compact_orb::show(&handle, &state) {
            let _ = state.controller.log("orb_show_failed", error);
        }
    });
}

fn show_tray_pane(app: &AppHandle, pane: &'static str) {
    let state = app.state::<AppState>();
    let _ = state.controller.log("tray_open", format!("menu; pane={pane}"));
    if let Err(error) = show_main_window(app, &state, false) {
        let _ = state.controller.log("window_error", error.to_string());
        return;
    }
    let _ = app.emit("freefall-navigate", pane);
    let delayed = app.clone();
    let _ = thread::spawn(move || {
        thread::sleep(Duration::from_millis(800));
        let _ = delayed.emit("freefall-navigate", pane);
    });
}

fn tray_uses_chinese() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::GetUserDefaultUILanguage;

        return (unsafe { GetUserDefaultUILanguage() } & 0x03ff) == 0x04;
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn tray_is_stoppable(snapshot: &AppSnapshot) -> bool {
    let live_active = !matches!(
        snapshot.live.phase,
        live::LivePhase::Off | live::LivePhase::Failed | live::LivePhase::Stopping
    );
    let task_active = snapshot
        .current_task
        .as_ref()
        .is_some_and(|task| task.state == "active");
    tray_presence::TrayState::classify(
        snapshot.pending_confirm.is_some(),
        live_active,
        task_active,
        snapshot.current_answer.is_some(),
        snapshot.connected,
    )
    .stoppable()
}

fn tray(app: &tauri::App, state: &AppState) -> tauri::Result<()> {
    let chinese = tray_uses_chinese();
    let status = MenuItem::with_id(
        app,
        "status",
        if chinese { "状态：空闲" } else { "Status: idle" },
        false,
        None::<&str>,
    )?;
    let open_label = if chinese { "打开 Freefall" } else { "Open Freefall" };
    let stop_label = if chinese {
        "停止当前工作"
    } else {
        "Stop current work"
    };
    let history_label = if chinese { "任务历史" } else { "Task history" };
    let models_label = if chinese { "模型服务" } else { "Model service" };
    let system_label = if chinese { "系统状态" } else { "System status" };
    let orb_label = if chinese {
        "收起为悬浮圆球"
    } else {
        "Minimize to floating orb"
    };
    let quit_label = if chinese { "退出" } else { "Quit" };
    let open = MenuItem::with_id(app, "open", open_label, true, None::<&str>)?;
    let orb = MenuItem::with_id(app, "orb", orb_label, true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", stop_label, false, None::<&str>)?;
    let history = MenuItem::with_id(app, "history", history_label, true, None::<&str>)?;
    let models = MenuItem::with_id(app, "models", models_label, true, None::<&str>)?;
    let system = MenuItem::with_id(app, "system", system_label, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit_label, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&status, &open, &orb, &stop, &history, &models, &system, &quit])?;
    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| tauri::Error::AssetNotFound("default window icon".into()))?;
    TrayIconBuilder::with_id("freefall-poc")
        .icon(icon)
        .tooltip("Freefall")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => {
                let state = app.state::<AppState>();
                let _ = state.controller.log("tray_open", "menu");
                if let Err(error) = show_main_window(app, &state, false) {
                    let _ = state.controller.log("window_error", error.to_string());
                } else {
                    let _ = state.controller.open_command_box();
                }
            }
            "orb" => {
                let state = app.state::<AppState>();
                let _ = state.controller.log("tray_orb", "menu");
                request_show_orb(app);
            }
            "stop" => {
                let state = app.state::<AppState>();
                let _ = state.controller.log("tray_stop", "menu");
                if let Err(error) = stop_active_work(&state.controller, &state.session) {
                    let _ = state.controller.log("tray_stop_failed", error);
                }
            }
            "history" => show_tray_pane(app, "history"),
            "models" => show_tray_pane(app, "models"),
            "system" => show_tray_pane(app, "system"),
            "quit" => {
                let state = app.state::<AppState>();
                let _ = state.controller.log("tray_quit", "menu");
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                let state = app.state::<AppState>();
                let _ = state.controller.log("tray_open", "left_click");
                if let Err(error) = show_main_window(app, &state, false) {
                    let _ = state.controller.log("window_error", error.to_string());
                }
            }
        })
        .build(app)?;
    let status_for_thread = status.clone();
    let stop_for_thread = stop.clone();
    let app_for_thread = app.handle().clone();
    let _ = thread::Builder::new()
        .name("freefall-tray-status".into())
        .spawn(move || {
            // A confirmation the user cannot see is a confirmation the
            // user cannot give: the window may be hidden (it starts
            // hidden), so the card has to bring it up by itself.
            let mut confirm_shown = false;
            loop {
                thread::sleep(Duration::from_millis(600));
                let state = app_for_thread.state::<AppState>();
                let Ok(snapshot) = state.controller.snapshot() else {
                    continue;
                };
                let live_active = !matches!(
                    snapshot.live.phase,
                    live::LivePhase::Off | live::LivePhase::Failed | live::LivePhase::Stopping
                );
                let task_active = snapshot
                    .current_task
                    .as_ref()
                    .is_some_and(|task| task.state == "active");
                let presence = tray_presence::TrayState::classify(
                    snapshot.pending_confirm.is_some(),
                    live_active,
                    task_active,
                    snapshot.current_answer.is_some(),
                    snapshot.connected,
                );
                let _ = status_for_thread.set_text(presence.status(chinese));
                let _ = stop_for_thread.set_enabled(tray_is_stoppable(&snapshot));
                if let Some(tray) = app_for_thread.tray_by_id("freefall-poc") {
                    let _ = tray.set_tooltip(Some(presence.tooltip(chinese)));
                }
                if snapshot.pending_confirm.is_some() && !confirm_shown {
                    confirm_shown = true;
                    if let Err(error) = show_main_window(&app_for_thread, &state, false) {
                        let _ = state.controller.log("window_error", error.to_string());
                    } else {
                        let _ = state.controller.log("confirm_shown", "raised_for_confirmation");
                    }
                } else if snapshot.pending_confirm.is_none() {
                    confirm_shown = false;
                }
            }
        });
    let _ = state.controller.set_tray_ready();
    Ok(())
}

fn initial_snapshot(webview2_version: Option<String>, features: FeatureFlags) -> AppSnapshot {
    AppSnapshot {
        protocol_version: runtime::PROTOCOL_VERSION,
        revision: 0,
        startup_hidden: true,
        tray_ready: false,
        overlay_ready: false,
        overlay_backend: "pending".into(),
        hotkey_spec: HOTKEY.into(),
        hotkey_down: false,
        orb_voice_down: false,
        voice_input_active: false,
        hotkey_presses: 0,
        command_box_requests: 0,
        shortcuts_ready: false,
        consent_required: false,
        consented: false,
        screen_shared: false,
        disclosure_recipients: Vec::new(),
        disclosure_accepted_recipients: Vec::new(),
        drive_consent_required: false,
        drive_consented: false,
        live_consented: false,
        permissions: permissions_store::PermissionSettings::default(),
        audio_status: None,
        phase: "starting".into(),
        webview2_version,
        features,
        history_warning: None,
        live: live::LiveSession::default().ui(),
        speech: speech::SpeechUi::default(),
        connected: false,
        session_mode: "dry-run".into(),
        session_error: None,
        provider_health: None,
        pending_confirm: None,
        current_task: None,
        current_answer: None,
        answer_insert: runtime::AnswerInsertUi::Idle,
        model_sees_drawings: false,
        teaching: session::TeachingUi::default(),
    }
}

#[cfg(debug_assertions)]
fn start_capture_gate(app: AppHandle, controller: runtime::ControllerClient) {
    let watchdog = app.clone();
    let watchdog_controller = controller.clone();
    thread::spawn(move || {
        thread::sleep(std::time::Duration::from_secs(60));
        let _ = watchdog_controller.log("capture_gate", "timed out");
        watchdog.exit(2);
    });
    thread::spawn(move || {
        let result = (|| -> Result<(), String> {
            use freefall_client_core::backend::Capture;
            use freefall_client_core::privacy::CapturePlan;
            use freefall_windows::win::capture::WinCapture;

            let stage = |name: &str| {
                let _ = controller.log("capture_gate_stage", name);
            };
            stage("init");
            freefall_windows::win::init()?;
            overlay_native::set_capture_policy(true, false)?;
            thread::sleep(std::time::Duration::from_millis(350));
            let mut capture = WinCapture::new(None)?;
            stage("capture_ready");
            let bounds = capture.display_bounds(1).ok_or("display 1 is missing")?;
            let plan = CapturePlan {
                region: bounds,
                keep: None,
                windows: None,
                hide: Vec::new(),
                hide_password_managers: false,
            };
            let left = bounds[0] as i32 + 120;
            let top = bounds[1] as i32 + 120;
            if !overlay_native::show_line(&format!("highlight {left} {top} 240 120"), &[])? {
                return Err("overlay refused the capture-gate drawing".into());
            }
            let answer = freefall_protocol::InkDraw {
                shape: freefall_protocol::InkShape::Answer,
                params: serde_json::json!({
                    "id": "capture-gate-answer",
                    "x": left + 420,
                    "y": top + 150,
                    "w": 900,
                    "h": 560,
                    "title": "Freefall 答案",
                    "blocks": [
                        {"kind": "heading", "text": "Rich overlay 验证"},
                        {"kind": "paragraph", "text": "Direct2D / DirectWrite 中文与 English 抗锯齿文字"},
                        {"kind": "list", "items": ["透明卡片", "稳定布局"]},
                        {"kind": "code", "text": "cargo test --windows-app"}
                    ]
                })
                .as_object()
                .cloned()
                .unwrap_or_default(),
                color: None,
                ttl_ms: None,
            };
            if !overlay_native::apply_draw(&answer)? {
                return Err("overlay refused the capture-gate answer card".into());
            }
            stage("drawings_shown");
            thread::sleep(std::time::Duration::from_millis(350));
            let allowed = capture.grab(1, &plan)?;
            stage("allowed_captured");

            let old_start = overlay_native::renderer_start_generation();
            overlay_native::force_renderer_panic()?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
            while overlay_native::renderer_start_generation() <= old_start && std::time::Instant::now() < deadline {
                thread::sleep(std::time::Duration::from_millis(20));
            }
            if overlay_native::renderer_start_generation() <= old_start {
                return Err("overlay render thread did not restart after panic".into());
            }
            stage("panic_restarted");
            thread::sleep(std::time::Duration::from_millis(350));
            if !overlay_native::drawing_window_visible() {
                return Err("restarted render thread did not repaint its scene".into());
            }
            capture.invalidate();
            let panic_recovered = capture.grab(1, &plan)?;
            stage("panic_captured");

            let old_recovery = overlay_native::renderer_recovery_generation();
            overlay_native::force_renderer_recovery()?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while overlay_native::renderer_recovery_generation() <= old_recovery && std::time::Instant::now() < deadline
            {
                thread::sleep(std::time::Duration::from_millis(20));
            }
            if overlay_native::renderer_recovery_generation() <= old_recovery {
                return Err("overlay renderer did not rebuild".into());
            }
            stage("renderer_rebuilt");
            thread::sleep(std::time::Duration::from_millis(350));
            if !overlay_native::drawing_window_visible() {
                return Err("rebuilt drawing layer did not repaint its scene".into());
            }
            stage("recovery_invalidate_begin");
            capture.invalidate();
            stage("recovery_invalidate_done");
            let recovered = capture.grab(1, &plan)?;
            stage("recovery_captured");

            overlay_native::clear();
            thread::sleep(std::time::Duration::from_millis(350));
            if overlay_native::has_content() {
                return Err("overlay scene still has content after clear".into());
            }
            if overlay_native::drawing_window_visible() {
                return Err("drawing window is still visible after clear".into());
            }
            capture.invalidate();
            let cleared = capture.grab(1, &plan)?;
            stage("clear_captured");

            overlay_native::set_capture_policy(false, false)?;
            thread::sleep(std::time::Duration::from_millis(350));
            overlay_native::show_line(&format!("highlight {left} {top} 240 120"), &[])?;
            thread::sleep(std::time::Duration::from_millis(350));
            let excluded = capture.grab(1, &plan)?;
            stage("excluded_captured");

            overlay_native::set_capture_policy(true, true)?;
            thread::sleep(std::time::Duration::from_millis(350));
            let private = capture.grab(1, &plan)?;
            stage("private_captured");

            let directory = std::env::var_os("FREEFALL_CAPTURE_GATE_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("target")
                        .join("capture-gate")
                });
            std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
            std::fs::write(directory.join("allowed-with-drawing.jpg"), allowed.jpeg)
                .map_err(|error| error.to_string())?;
            std::fs::write(directory.join("allowed-after-panic.jpg"), panic_recovered.jpeg)
                .map_err(|error| error.to_string())?;
            std::fs::write(directory.join("allowed-after-recovery.jpg"), recovered.jpeg)
                .map_err(|error| error.to_string())?;
            std::fs::write(directory.join("allowed-after-clear.jpg"), cleared.jpeg)
                .map_err(|error| error.to_string())?;
            std::fs::write(directory.join("excluded-with-drawing.jpg"), excluded.jpeg)
                .map_err(|error| error.to_string())?;
            std::fs::write(directory.join("private-with-drawing.jpg"), private.jpeg)
                .map_err(|error| error.to_string())?;
            stage("frames_written");
            Ok(())
        })();
        match result {
            Ok(()) => {
                let _ = controller.log("capture_gate", "frames_written");
                app.exit(0);
            }
            Err(error) => {
                let _ = controller.log("capture_gate", error);
                app.exit(1);
            }
        }
    });
}

#[cfg(debug_assertions)]
struct InteractionRestore {
    cursor: windows::Win32::Foundation::POINT,
    foreground: windows::Win32::Foundation::HWND,
}

#[cfg(debug_assertions)]
static INTERACTION_PROBE_CLICKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(debug_assertions)]
fn clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    unsafe {
        OpenClipboard(None).ok()?;
        let result = (|| {
            let handle = GetClipboardData(13).ok()?;
            let hglobal = windows::Win32::Foundation::HGLOBAL(handle.0);
            let size = GlobalSize(hglobal);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() || size < 2 {
                return None;
            }
            let units = std::slice::from_raw_parts(ptr, size / 2);
            let len = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..len]);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

fn set_clipboard_text(text: &str) -> bool {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut written = false;
        if let Ok(handle) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let pointer = GlobalLock(handle);
            if !pointer.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), pointer.cast::<u8>(), bytes);
                let _ = GlobalUnlock(handle);
                written = SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(handle.0))).is_ok();
            }
            if !written {
                let _ = GlobalFree(Some(handle));
            }
        }
        let _ = CloseClipboard();
        written
    }
}

#[cfg(debug_assertions)]
struct ClipboardRestore(Option<String>);

#[cfg(debug_assertions)]
impl Drop for ClipboardRestore {
    fn drop(&mut self) {
        if let Some(text) = &self.0 {
            set_clipboard_text(text);
        }
    }
}

#[cfg(debug_assertions)]
struct InteractionProbe(windows::Win32::Foundation::HWND);

#[cfg(debug_assertions)]
impl Drop for InteractionProbe {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0);
        }
    }
}

#[cfg(debug_assertions)]
unsafe extern "system" fn interaction_probe_window_proc(
    hwnd: windows::Win32::Foundation::HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    if message == windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP {
        INTERACTION_PROBE_CLICKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        return windows::Win32::Foundation::LRESULT(0);
    }
    unsafe { windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[cfg(debug_assertions)]
fn interaction_probe(x: i32, y: i32, width: i32, height: i32) -> Result<InteractionProbe, String> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_POPUP,
    };

    let instance = unsafe { GetModuleHandleW(None) }.map_err(|error| error.to_string())?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(interaction_probe_window_proc),
        hInstance: instance.into(),
        lpszClassName: windows::core::w!("FreefallInteractionProbe"),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            windows::core::w!("FreefallInteractionProbe"),
            windows::core::w!("Freefall interaction probe"),
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|error| format!("interaction gate: probe window: {error}"))?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(InteractionProbe(hwnd))
    }
}

#[cfg(debug_assertions)]
impl Drop for InteractionRestore {
    fn drop(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetCursorPos, SetForegroundWindow};
        unsafe {
            let _ = SetCursorPos(self.cursor.x, self.cursor.y);
            if !self.foreground.0.is_null() && GetForegroundWindow() != self.foreground {
                let _ = SetForegroundWindow(self.foreground);
            }
        }
    }
}

#[cfg(debug_assertions)]
fn send_mouse(
    records: &[(i32, i32, windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS)],
) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT, SendInput};
    let inputs: Vec<INPUT> = records
        .iter()
        .map(|(dx, dy, flags)| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: *dx,
                    dy: *dy,
                    mouseData: 0,
                    dwFlags: *flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        })
        .collect();
    let accepted = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    (accepted as usize == inputs.len())
        .then_some(())
        .ok_or_else(|| format!("interaction gate: SendInput accepted {accepted} of {}", inputs.len()))
}

#[cfg(debug_assertions)]
fn move_and_notify_mouse(x: i32, y: i32) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_MOVE;
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
    unsafe { SetCursorPos(x, y) }.map_err(|error| format!("interaction gate: cursor move: {error}"))?;
    thread::sleep(Duration::from_millis(20));
    send_mouse(&[(1, 0, MOUSEEVENTF_MOVE), (-1, 0, MOUSEEVENTF_MOVE)])
}

#[cfg(debug_assertions)]
fn wait_for_interaction(condition: impl Fn() -> bool, label: &str) -> Result<(), String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        if condition() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(format!("interaction gate: timed out waiting for {label}"))
}

#[cfg(debug_assertions)]
fn wait_for_interaction_with_messages(condition: impl Fn() -> bool, label: &str) -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if condition() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(format!("interaction gate: timed out waiting for {label}"))
}

#[cfg(debug_assertions)]
fn start_interaction_gate(app: AppHandle, controller: runtime::ControllerClient, probe: isize) {
    let watchdog = app.clone();
    let watchdog_controller = controller.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(30));
        let _ = watchdog_controller.log("interaction_gate", "timed out");
        watchdog.exit(2);
    });
    thread::spawn(move || {
        let result = (|| -> Result<(), String> {
            use windows::Win32::Foundation::POINT;
            use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
            use windows::Win32::UI::WindowsAndMessaging::{
                GetCursorPos, GetForegroundWindow, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
            };

            freefall_windows::win::init()?;
            let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
            let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
            let left = (width - 420).max(160) / 4;
            let top = (height - 220).max(160) / 4;
            let card = freefall_protocol::InkDraw {
                shape: freefall_protocol::InkShape::Card,
                params: serde_json::json!({
                    "id": "interaction-gate-card",
                    "x": left,
                    "y": top,
                    "w": 420,
                    "h": 220,
                    "title": "Interaction gate",
                    "blocks": [
                        {"kind": "paragraph", "text": "Outside points pass through; only this card consumes clicks."}
                    ]
                })
                .as_object()
                .cloned()
                .unwrap_or_default(),
                color: None,
                ttl_ms: None,
            };
            if !overlay_native::apply_draw(&card)? {
                return Err("interaction gate: card was not accepted".into());
            }
            thread::sleep(Duration::from_millis(450));
            if !overlay_native::drawing_window_visible() {
                return Err("interaction gate: drawing window is not visible".into());
            }
            let handles = overlay_native::interaction_window_handles();
            if handles[0] == 0 || handles[1] == 0 {
                return Err("interaction gate: overlay handles are missing".into());
            }
            let (copy_x, copy_y) = overlay_native::interaction_centers()
                .into_iter()
                .find(|(action, _, _)| action == "copy")
                .map(|(_, x, y)| (x, y))
                .ok_or("interaction gate: copy hit region is missing")?;
            let _clipboard_restore = ClipboardRestore(clipboard_text());
            let mut cursor = POINT::default();
            unsafe { GetCursorPos(&mut cursor) }.map_err(|error| format!("interaction gate: cursor read: {error}"))?;
            let _restore = InteractionRestore {
                cursor,
                foreground: unsafe { GetForegroundWindow() },
            };
            let outside_x = left - 40;
            let outside_y = top + 20;
            if probe == 0 {
                return Err("interaction gate: native probe is missing".into());
            }
            move_and_notify_mouse(outside_x, outside_y)?;
            wait_for_interaction(overlay_native::draw_window_is_transparent, "default transparent style")?;
            let foreground = unsafe { GetForegroundWindow() };
            let probe_clicks = INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst);
            let actions = overlay_native::action_generation();
            send_mouse(&[(0, 0, MOUSEEVENTF_LEFTDOWN), (0, 0, MOUSEEVENTF_LEFTUP)])?;
            if let Err(error) = wait_for_interaction_with_messages(
                || {
                    INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst) > probe_clicks
                        && overlay_native::action_generation() == actions
                        && unsafe { GetForegroundWindow() == foreground }
                },
                "click through to the native window below",
            ) {
                return Err(format!(
                    "{error}; probe_clicks={}->{}; actions={}->{}; foreground_stable={}; transparent={}",
                    probe_clicks,
                    INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst),
                    actions,
                    overlay_native::action_generation(),
                    unsafe { GetForegroundWindow() == foreground },
                    overlay_native::draw_window_is_transparent()
                ));
            }
            let _ = controller.log("interaction_gate", "outside_click_reached_native_window");

            let body_x = left + 210;
            let body_y = top + 110;
            move_and_notify_mouse(body_x, body_y)?;
            wait_for_interaction(
                overlay_native::draw_window_is_transparent,
                "card body transparent style",
            )?;
            let foreground = unsafe { GetForegroundWindow() };
            let probe_clicks = INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst);
            let actions = overlay_native::action_generation();
            send_mouse(&[(0, 0, MOUSEEVENTF_LEFTDOWN), (0, 0, MOUSEEVENTF_LEFTUP)])?;
            wait_for_interaction_with_messages(
                || {
                    INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst) > probe_clicks
                        && overlay_native::action_generation() == actions
                        && unsafe { GetForegroundWindow() == foreground }
                },
                "card body click through",
            )?;
            let _ = controller.log("interaction_gate", "card_body_click_reached_native_window");

            move_and_notify_mouse(copy_x, copy_y)?;
            wait_for_interaction(
                || !overlay_native::draw_window_is_transparent(),
                "registered button hit",
            )?;
            let _ = controller.log("interaction_gate", "registered_button_hit");

            let probe_clicks = INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst);
            let actions = overlay_native::action_generation();
            send_mouse(&[(0, 0, MOUSEEVENTF_LEFTDOWN), (0, 0, MOUSEEVENTF_LEFTUP)])?;
            wait_for_interaction_with_messages(
                || {
                    clipboard_text().is_some_and(|text| {
                        text.contains("Interaction gate")
                            && text.contains("Outside points pass through; only this card consumes clicks.")
                    }) && overlay_native::action_generation() == actions
                        && INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst) == probe_clicks
                        && unsafe { GetForegroundWindow() == foreground }
                },
                "copy button clipboard write without focus change",
            )?;
            let _ = controller.log("interaction_gate", "copy_button_copied_without_focus_change");

            move_and_notify_mouse(outside_x, outside_y)?;
            wait_for_interaction(overlay_native::draw_window_is_transparent, "pass-through restoration")?;
            let probe_clicks = INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst);
            send_mouse(&[(0, 0, MOUSEEVENTF_LEFTDOWN), (0, 0, MOUSEEVENTF_LEFTUP)])?;
            wait_for_interaction_with_messages(
                || INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst) > probe_clicks,
                "restored click through",
            )?;
            let _ = controller.log("interaction_gate", "pass_through_restored");

            let (dismiss_x, dismiss_y) = overlay_native::interaction_centers()
                .into_iter()
                .find(|(action, _, _)| action == "dismiss")
                .map(|(_, x, y)| (x, y))
                .ok_or("interaction gate: dismiss hit region is missing")?;
            move_and_notify_mouse(dismiss_x, dismiss_y)?;
            wait_for_interaction(
                || !overlay_native::draw_window_is_transparent(),
                "registered dismiss hit",
            )?;
            let probe_clicks = INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst);
            let actions = overlay_native::action_generation();
            send_mouse(&[(0, 0, MOUSEEVENTF_LEFTDOWN), (0, 0, MOUSEEVENTF_LEFTUP)])?;
            wait_for_interaction_with_messages(
                || {
                    overlay_native::action_generation() > actions
                        && INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst) == probe_clicks
                        && unsafe { GetForegroundWindow() == foreground }
                },
                "dismiss action without focus change",
            )?;
            let _ = controller.log("interaction_gate", "dismiss_button_reported_without_focus_change");
            overlay_native::clear();
            Ok(())
        })();
        match result {
            Ok(()) => {
                let _ = controller.log("interaction_gate", "passed");
                app.exit(0);
            }
            Err(error) => {
                let _ = controller.log("interaction_gate", error);
                app.exit(1);
            }
        }
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let webview2 = webview2::installed_version();
    let feature_spec = std::env::var("FREEFALL_FEATURES").ok();
    let (features, feature_error) = match FeatureFlags::parse(feature_spec.as_deref()) {
        Ok(flags) => (flags, None),
        Err(error) => (FeatureFlags::default(), Some(error)),
    };
    let mut initial = initial_snapshot(webview2.clone(), features);
    let setup_args = args.clone();
    let consent_path = consent_store::default_path();
    let probe_run = setup_args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "--self-test" | "--capture-gate" | "--interaction-gate" | "--hidden-probe"
        )
    });
    let builder = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            parity_integration::pointer_tolerance_get,
            parity_integration::pointer_tolerance_set,
            parity_integration::chatgpt_status,
            parity_integration::chatgpt_login,
            parity_integration::chatgpt_cancel,
            parity_integration::ollama_status,
            parity_integration::ollama_start,
            parity_integration::ollama_pull,
            parity_integration::ollama_cancel,
            parity_integration::demo_first_task,
            parity_integration::update_status,
            parity_integration::update_daily,
            parity_integration::update_check,
            parity_integration::update_download,
            parity_integration::update_install,
            parity_integration::update_rollback,
            get_snapshot,
            privacy_capture_policy,
            shortcut_settings_get,
            save_shortcut_settings,
            brain_settings_get,
            brain_runtime_status_get,
            restart_local_brain,
            startup_registration_get,
            set_startup_registration,
            save_brain_settings,
            content_settings_get,
            save_content_settings,
            safety_settings_get,
            save_safety_settings,
            memory_get,
            memory_clear,
            diagnostic_report_copy,
            app_version,
            app_notes_get,
            app_notes_add,
            app_notes_remove,
            app_notes_clear,
            onboarding_get,
            onboarding_update,
            onboarding_complete,
            onboarding_reset,
            request_consent,
            approve_consent,
            deny_consent,
            permissions_get,
            save_permissions,
            request_drive_consent,
            approve_drive_consent,
            deny_drive_consent,
            history_list,
            history_replay,
            history_log,
            live_start,
            live_consent,
            live_stop,
            set_speech_settings,
            set_speech_api_key,
            clear_speech_api_key,
            speech_test,
            speech_stop,
            stt_settings_get,
            save_stt_settings,
            save_stt_api_key,
            clear_stt_api_key,
            local_speech_models_get,
            install_local_speech_model,
            cancel_local_speech_model,
            remove_local_speech_model,
            live_key_status,
            save_live_key,
            clear_live_key,
            live_provider_get,
            select_live_provider,
            microphone_settings_get,
            save_microphone_selection,
            capability_readiness_get,
            open_sound_settings,
            model_settings_get,
            model_readiness_check,
            save_model_settings,
            save_model_key,
            verify_model_key,
            clear_model_key,
            magpie_models,
            configure_magpie,
            connect_session,
            submit_text,
            confirm_task,
            stop_task,
            minimize_to_orb,
            orb_start_drag,
            orb_context_menu,
            orb_toggle_voice,
            orb_select_mode,
            orb_toggle_live,
            orb_stop,
            orb_restore_main,
            orb_quit,
            dismiss_current_answer,
            insert_current_answer,
            set_model_sees_drawings,
            clear_overlay,
            pause_overlay,
            save_overlay_annotations,
            restore_overlay_annotations,
            clear_saved_overlay_annotations,
            lesson_previous,
            lesson_next,
            poc_report,
            finish_poc
        ])
        .setup(move |app| {
            let log_path = std::env::var_os("FREEFALL_POC_LOG")
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::temp_dir().join("freefall-tauri-poc.log"));
            let clock: Arc<dyn Clock> = Arc::new(SystemClock);
            let events: Arc<dyn EventSink> = Arc::new(TauriEventSink(app.handle().clone()));
            let worker = ControllerWorker::start(
                initial.clone(),
                log_path.clone(),
                HistoryStore::default_path(),
                clock,
                events,
                audio::unavailable(),
            )
            .map_err(std::io::Error::other)?;
            let controller = worker.client();
            let content_settings = Arc::new(ContentSettingsStore::load(ContentSettingsStore::default_path()));
            let memory = Arc::new(MemoryStore::load(MemoryStore::default_path()));
            let app_notes = Arc::new(AppNotesStore::load(AppNotesStore::default_path()));
            let safety_settings = Arc::new(SafetySettingsStore::load(SafetySettingsStore::default_path()));
            let session_worker = session::SessionWorker::start(
                controller.clone(),
                memory.clone(),
                content_settings.clone(),
                safety_settings.clone(),
            )
            .map_err(std::io::Error::other)?;
            let session = session_worker.client();
            let annotation_path = annotation_store::default_path();
            let model_settings = Arc::new(ModelSettings::load(ModelSettings::default_path()));
            match migrate_saved_magpie_selection(&model_settings) {
                Ok(true) => {
                    let _ = controller.log("magpie_selection_migrated", "provider=magpie");
                }
                Ok(false) => {}
                Err(error) => {
                    let _ = controller.log("magpie_selection_migration_failed", error);
                }
            }
            let app_state = AppState {
                controller: controller.clone(),
                session,
                annotation_path,
                consent_path,
                permissions_path: permissions_store::default_path(),
                brain: Arc::new(BrainManager::new(BrainLaunchOptions::default())),
                brain_settings: Arc::new(BrainSettingsStore::load(BrainSettingsStore::default_path())),
                content_settings,
                memory,
                app_notes,
                safety_settings,
                log_path,
                live_settings: Arc::new(LiveSettings::load(LiveSettings::default_path())),
                model_settings,
                stt_settings: Arc::new(SttSettingsStore::load(SttSettingsStore::default_path())),
                local_stt: Arc::new(LocalSpeechManager::new()),
                shortcuts: Arc::new(shortcuts::ShortcutStore::load(shortcuts::ShortcutStore::default_path())),
                onboarding: Arc::new(onboarding::OnboardingStore::load(
                    onboarding::OnboardingStore::default_path(),
                )),
                pointer_tolerance: Arc::new(pointer_tolerance::PointerToleranceStore::load(
                    pointer_tolerance::PointerToleranceStore::default_path(),
                )),
                chatgpt_sign_in: Arc::new(chatgpt_plan::ChatGptSignIn::new()),
                ollama: Arc::new(ollama_lifecycle::OllamaLifecycle::new(parity_integration::python_runtime())),
                updates: Arc::new(update_manager::UpdateManager::new(
                    HistoryStore::default_path().parent().unwrap_or(Path::new(".")).to_path_buf(),
                    env!("CARGO_PKG_VERSION"),
                )),
                last_connection: Arc::new(Mutex::new(None)),
                orb_position: compact_orb::PositionStore::new(compact_orb::PositionStore::default_path()),
                focus: Arc::new(focus::FocusKeeper::new()),
            };
            app.manage(app_state.clone());
            let stored_permissions = permissions_store::load(&app_state.permissions_path);
            if stored_permissions.configured {
                if let Err(error) = apply_persisted_permissions(&app_state) {
                    let _ = controller.log("permissions_restore_failed", error);
                }
            } else if let Err(error) = refresh_data_disclosure(&app_state, false) {
                let _ = controller.log("disclosure_refresh_failed", error);
            }
            if !probe_run {
                spawn_auto_connect(app_state.clone(), DEFAULT_BRAIN_URL.into());
            }
            parity_integration::spawn_update_daily_check(app.handle().clone());
            if let Some(error) = &feature_error {
                let _ = controller.log("features_refused", error);
            }
            let _ = controller.log(
                "webview2_detected",
                webview2.clone().unwrap_or_else(|| "missing".into()),
            );
            let _ = controller.log(
                "startup_hidden",
                format!("hidden_probe={}", setup_args.iter().any(|arg| arg == "--hidden-probe")),
            );
            #[cfg(debug_assertions)]
            let interaction_gate = setup_args.iter().any(|arg| arg == "--interaction-gate");
            #[cfg(debug_assertions)]
            let interaction_probe_handle = if interaction_gate {
                use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
                let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
                let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
                let left = (width - 420).max(160) / 4;
                let top = (height - 220).max(160) / 4;
                let probe = interaction_probe(left - 100, top - 20, 620, 300)?;
                let handle = probe.0.0 as isize;
                use windows::Win32::Foundation::POINT;
                use windows::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
                use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};
                let mut cursor = POINT::default();
                unsafe { GetCursorPos(&mut cursor) }
                    .map_err(|error| format!("interaction gate: cursor read: {error}"))?;
                thread::sleep(Duration::from_millis(80));
                move_and_notify_mouse(left - 50, top + 30)?;
                let clicks = INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst);
                send_mouse(&[(0, 0, MOUSEEVENTF_LEFTDOWN), (0, 0, MOUSEEVENTF_LEFTUP)])?;
                wait_for_interaction_with_messages(
                    || INTERACTION_PROBE_CLICKS.load(std::sync::atomic::Ordering::SeqCst) > clicks,
                    "native probe self-test",
                )?;
                let _ = unsafe { SetCursorPos(cursor.x, cursor.y) };
                std::mem::forget(probe);
                handle
            } else {
                0
            };

            if features.rich_overlay {
                overlay_native::start()?;
                let _ = controller.set_overlay_ready();
            } else {
                let _ = controller.log("overlay_disabled", "feature=rich_overlay");
            }
            let stop_controller = controller.clone();
            let stop_session = app_state.session.clone();
            let stop_action: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                let _ = stop_controller.log("shortcut_stop_triggered", "configured");
                let _ = stop_active_work(&stop_controller, &stop_session);
            });
            let emergency_controller = controller.clone();
            let emergency_session = app_state.session.clone();
            let emergency_app = app.handle().clone();
            let emergency_action: Arc<dyn Fn(&'static str) + Send + Sync> = Arc::new(move |reason| {
                let _ = emergency_controller.log("emergency_stop_triggered", reason);
                let _ = stop_active_work(&emergency_controller, &emergency_session);
                if reason == "keyboard_monitor_lost" {
                    emergency_app.exit(0);
                }
            });
            emergency_stop::spawn(emergency_action)?;
            let open_app = app.handle().clone();
            let open_controller = controller.clone();
            let open_action: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                let _ = open_controller.log("shortcut_open_triggered", "configured");
                let state = open_app.state::<AppState>();
                let _ = show_main_window(&open_app, &state, false);
                let _ = open_controller.open_command_box();
            });
            hotkey::spawn(
                controller.clone(),
                Arc::clone(&app_state.shortcuts),
                stop_action,
                open_action,
            )?;
            let _ = controller.set_shortcuts_ready();
            tray(app, &app.state::<AppState>())?;

            let selftest = setup_args.iter().any(|arg| arg == "--self-test");
            #[cfg(debug_assertions)]
            let capture_gate = setup_args.iter().any(|arg| arg == "--capture-gate");
            let hidden_probe = setup_args.iter().any(|arg| arg == "--hidden-probe");
            let show = setup_args.iter().any(|arg| arg == "--show");
            if selftest || show {
                show_main_window(app.handle(), &app.state::<AppState>(), selftest)?;
            }
            if setup_args.iter().any(|arg| arg == "--orb") {
                request_show_orb(app.handle());
            }
            #[cfg(debug_assertions)]
            if capture_gate {
                start_capture_gate(app.handle().clone(), controller.clone());
            }
            #[cfg(debug_assertions)]
            if interaction_gate {
                start_interaction_gate(app.handle().clone(), controller.clone(), interaction_probe_handle);
            }
            if hidden_probe {
                let handle = app.handle().clone();
                let controller = controller.clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_secs(3));
                    let _ = controller.log("hidden_probe_complete", "no_window_created=true");
                    handle.exit(0);
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == compact_orb::ORB_WINDOW
                && let tauri::WindowEvent::Moved(position) = event
            {
                let state = window.app_handle().state::<AppState>();
                state.orb_position.schedule_save(compact_orb::OrbPosition {
                    x: position.x,
                    y: position.y,
                });
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
                let state = window.app_handle().state::<AppState>();
                if window.label() == compact_orb::ORB_WINDOW {
                    compact_orb::save_on_exit(window.app_handle(), &state);
                    let _ = state.controller.log("orb_hidden", "close_to_tray");
                } else {
                    let _ = state.controller.log("window_hidden", "close_to_tray");
                }
            }
        });

    let app = builder
        .build(tauri::generate_context!())
        .expect("failed to build Freefall");
    app.run(|app, event| {
        if matches!(event, RunEvent::Exit) {
            let state = app.state::<AppState>();
            let exit_controller = state.controller.clone();
            let exit_session = state.session.clone();
            let _ = exit_controller.log("app_exit", "event_loop_stopped");
            compact_orb::save_on_exit(app, &state);
            let _ = exit_session.shutdown();
            state.brain.stop();
            state.chatgpt_sign_in.cancel_all();
            state.ollama.cancel();
            state.ollama.stop();
            let _ = exit_controller.shutdown();
        }
    });
}

#[cfg(test)]
mod runtime_tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use freefall_client_core::host::HostEvent;
    use freefall_protocol::{ClockReport, CommandResult, Commands, TaskId, WireCommand};
    use runtime::{ConfirmPrompt, ControllerClient};

    #[derive(Default)]
    struct FakeSink(Mutex<Vec<BackendEvent>>);

    impl EventSink for FakeSink {
        fn publish(&self, event: BackendEvent) {
            self.0.lock().unwrap().push(event);
        }
    }

    static NEXT_HARNESS: AtomicU64 = AtomicU64::new(1);

    fn audio_factory() -> crate::audio::AudioFactory {
        Arc::new(|| Ok(Box::new(crate::testing::FakeAudioDevice::default())))
    }

    fn process_metrics() -> (usize, u32, u32) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount};

        unsafe {
            let process = GetCurrentProcess();
            let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
            memory.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let _ = GetProcessMemoryInfo(
                process,
                (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                memory.cb,
            );
            let mut handles = 0u32;
            let _ = GetProcessHandleCount(process, &mut handles);

            let current_pid = GetCurrentProcessId();
            let mut threads = 0u32;
            if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
                let mut entry = THREADENTRY32 {
                    dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
                    ..Default::default()
                };
                if Thread32First(snapshot, &mut entry).is_ok() {
                    loop {
                        if entry.th32OwnerProcessID == current_pid {
                            threads = threads.saturating_add(1);
                        }
                        if Thread32Next(snapshot, &mut entry).is_err() {
                            break;
                        }
                    }
                }
                let _ = CloseHandle(snapshot);
            }
            (memory.PrivateUsage, handles, threads)
        }
    }

    struct Harness {
        client: ControllerClient,
        worker: Option<ControllerWorker>,
        sink: Arc<FakeSink>,
        log: PathBuf,
        history: PathBuf,
    }

    impl Harness {
        fn new(features: FeatureFlags) -> Self {
            let sink = Arc::new(FakeSink::default());
            let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
            let directory = std::env::temp_dir().join(format!("freefall-controller-{}-{sequence}", std::process::id()));
            let log = directory.join("controller.log");
            let history = directory.join("history.json");
            let worker = ControllerWorker::start(
                initial_snapshot(Some("test-webview".into()), features),
                log.clone(),
                history.clone(),
                Arc::new(crate::testing::FakeClock::new(42)),
                sink.clone(),
                audio_factory(),
            )
            .unwrap();
            let client = worker.client();
            Self {
                client,
                worker: Some(worker),
                sink,
                log,
                history,
            }
        }

        fn finish(mut self) {
            self.worker.take().unwrap().shutdown().unwrap();
            let _ = std::fs::remove_dir_all(self.log.parent().unwrap());
        }

        fn with_speech(features: FeatureFlags) -> (Self, Arc<crate::speech::test_support::RecordingState>) {
            let state = Arc::new(crate::speech::test_support::RecordingState::default());
            let sink = Arc::new(FakeSink::default());
            let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
            let directory =
                std::env::temp_dir().join(format!("freefall-speech-controller-{}-{sequence}", std::process::id()));
            let log = directory.join("controller.log");
            let history = directory.join("history.json");
            let worker = ControllerWorker::start_with_speech_factory(
                initial_snapshot(Some("test-webview".into()), features),
                log.clone(),
                history.clone(),
                Arc::new(crate::testing::FakeClock::new(42)),
                sink.clone(),
                audio_factory(),
                crate::speech::test_support::recording_factory(state.clone()),
            )
            .unwrap();
            let client = worker.client();
            (
                Self {
                    client,
                    worker: Some(worker),
                    sink,
                    log,
                    history,
                },
                state,
            )
        }
    }

    #[track_caller]
    fn eventually(predicate: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if predicate() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("condition was not reached before timeout");
    }

    #[test]
    fn reply_voice_is_off_by_default_and_does_not_create_an_engine() {
        let (harness, state) = Harness::with_speech(FeatureFlags::default());
        let snapshot = harness.client.snapshot().unwrap();
        assert!(!snapshot.speech.enabled);
        assert_eq!(snapshot.speech.status, "disabled");
        harness.client.speech_say("SENTINEL-unread-answer").unwrap();
        thread::sleep(Duration::from_millis(60));
        assert!(state.spoken.lock().unwrap().is_empty());
        assert_eq!(state.created.load(Ordering::SeqCst), 0);
        assert!(
            !std::fs::read_to_string(&harness.log)
                .unwrap_or_default()
                .contains("SENTINEL-unread-answer")
        );
        harness.finish();
    }

    #[test]
    fn reply_voice_stops_for_hotkey_live_disable_and_disconnect() {
        let (harness, state) = Harness::with_speech(FeatureFlags {
            live_duplex: true,
            ..FeatureFlags::default()
        });
        let enabled = harness
            .client
            .set_speech_settings(SpeechSettings {
                enabled: true,
                engine: speech::SpeechEngineKind::System,
                voice: None,
                rate: 0.5,
            })
            .unwrap();
        assert!(enabled.speech.enabled);

        harness.client.speech_say("first").unwrap();
        eventually(|| !state.spoken.lock().unwrap().is_empty());
        harness.client.speech_say("must-not-play-after-hotkey").unwrap();
        harness.client.set_hotkey(true).unwrap();
        eventually(|| state.stops.load(Ordering::SeqCst) >= 1);
        thread::sleep(Duration::from_millis(60));
        assert!(
            !state
                .spoken
                .lock()
                .unwrap()
                .iter()
                .any(|(text, _)| text == "must-not-play-after-hotkey")
        );

        harness.client.set_hotkey(false).unwrap();
        let before_live = state.spoken.lock().unwrap().len();
        harness.client.speech_say("stop-for-live").unwrap();
        eventually(|| state.spoken.lock().unwrap().len() > before_live);
        let stops = state.stops.load(Ordering::SeqCst);
        harness.client.live_start().unwrap();
        eventually(|| state.stops.load(Ordering::SeqCst) > stops);

        let _ = harness.client.live_stop().unwrap();
        harness.client.live_finish_stop().unwrap();
        let before_disable = state.spoken.lock().unwrap().len();
        harness.client.speech_say("stop-when-disabled").unwrap();
        eventually(|| state.spoken.lock().unwrap().len() > before_disable);
        let stops = state.stops.load(Ordering::SeqCst);
        let disabled = harness
            .client
            .set_speech_settings(SpeechSettings {
                enabled: false,
                engine: speech::SpeechEngineKind::System,
                voice: None,
                rate: 0.5,
            })
            .unwrap();
        assert!(!disabled.speech.enabled);
        eventually(|| state.stops.load(Ordering::SeqCst) > stops);
        thread::sleep(Duration::from_millis(30));
        assert_eq!(harness.client.snapshot().unwrap().speech.status, "disabled");

        let _ = harness
            .client
            .set_speech_settings(SpeechSettings {
                enabled: true,
                engine: speech::SpeechEngineKind::System,
                voice: None,
                rate: 0.5,
            })
            .unwrap();
        let before_disconnect = state.spoken.lock().unwrap().len();
        harness.client.speech_say("stop-on-disconnect").unwrap();
        eventually(|| state.spoken.lock().unwrap().len() > before_disconnect);
        let stops = state.stops.load(Ordering::SeqCst);
        harness
            .client
            .session_status(false, Some("test disconnect".into()))
            .unwrap();
        eventually(|| state.stops.load(Ordering::SeqCst) > stops);
        harness.finish();
    }

    #[test]
    fn reply_answer_is_transient_in_ui_only_and_not_persisted() {
        let (harness, state) = Harness::with_speech(FeatureFlags {
            history_v2: true,
            ..FeatureFlags::default()
        });
        harness
            .client
            .set_speech_settings(SpeechSettings {
                enabled: true,
                engine: speech::SpeechEngineKind::System,
                voice: None,
                rate: 0.7,
            })
            .unwrap();
        let marker = "SENTINEL-voice-only-7f4d";
        harness.client.speech_say(marker).unwrap();
        eventually(|| state.spoken.lock().unwrap().iter().any(|(text, _)| text == marker));
        assert_eq!(
            harness.client.snapshot().unwrap().current_answer.as_deref(),
            Some(marker)
        );
        let log = harness.log.clone();
        let history = harness.history.clone();
        let speech = crate::speech::settings_path(&history);
        let persisted = [log, history, speech]
            .into_iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .collect::<Vec<_>>();
        harness.finish();
        for text in persisted {
            assert!(!text.contains(marker));
        }
    }

    #[test]
    fn answer_insert_status_is_transient_and_resets_with_the_answer() {
        let harness = Harness::new(FeatureFlags::default());
        harness.client.speech_say("Insert this answer").unwrap();
        harness
            .client
            .answer_insert_state(runtime::AnswerInsertUi::Inserting)
            .unwrap();
        assert_eq!(
            harness.client.snapshot().unwrap().answer_insert,
            runtime::AnswerInsertUi::Inserting
        );
        harness
            .client
            .answer_insert_state(runtime::AnswerInsertUi::Inserted)
            .unwrap();
        assert_eq!(
            harness.client.snapshot().unwrap().answer_insert,
            runtime::AnswerInsertUi::Inserted
        );
        let dismissed = harness.client.dismiss_current_answer().unwrap();
        assert!(dismissed.current_answer.is_none());
        assert_eq!(dismissed.answer_insert, runtime::AnswerInsertUi::Idle);

        harness.client.speech_say("A new answer").unwrap();
        harness
            .client
            .answer_insert_state(runtime::AnswerInsertUi::Failed)
            .unwrap();
        harness.client.speech_say("A newer answer").unwrap();
        assert_eq!(
            harness.client.snapshot().unwrap().answer_insert,
            runtime::AnswerInsertUi::Idle
        );
        harness.finish();
    }

    #[test]
    fn approved_insert_confirmation_yields_to_the_target_before_replying() {
        use runtime::AnswerInsertUi::{Idle, Inserting};

        assert!(confirmation_returns_to_target(
            Inserting,
            Some("confirm-1"),
            "confirm-1",
            true
        ));
        assert!(!confirmation_returns_to_target(
            Inserting,
            Some("confirm-1"),
            "confirm-1",
            false
        ));
        assert!(!confirmation_returns_to_target(
            Idle,
            Some("confirm-1"),
            "confirm-1",
            true
        ));
        assert!(!confirmation_returns_to_target(
            Inserting,
            Some("confirm-2"),
            "confirm-1",
            true
        ));
        assert!(!confirmation_returns_to_target(Inserting, None, "confirm-1", true));
    }

    #[test]
    fn an_approved_confirmation_gives_the_keyboard_back_before_the_reply() {
        // The brain sends the approved line the moment it hears the yes,
        // so a yes in Drive mode has to hand the keyboard back first.
        assert!(returns_the_keyboard_before_answering(true));
        // A no sends nothing, so there is no keyboard to hand back.
        assert!(!returns_the_keyboard_before_answering(false));
    }

    #[test]
    fn current_task_and_home_cancel_keep_confirmation_and_progress_in_memory() {
        let harness = Harness::new(FeatureFlags::default());
        harness
            .client
            .history_apply(history_event_task(
                7,
                "active",
                "Review the current page",
                vec!["reading the page", "checking the open item"],
            ))
            .unwrap();
        let active = harness.client.snapshot().unwrap();
        let task = active.current_task.as_ref().unwrap();
        assert_eq!(task.id, "7");
        assert_eq!(task.state, "active");
        assert_eq!(task.title, "Review the current page");
        assert_eq!(task.notes[1], "checking the open item");
        assert!(task.started_at_ms.is_some());
        assert!(task.ended_at_ms.is_none());

        harness
            .client
            .set_confirm(Some(ConfirmPrompt {
                id: "confirm-1".into(),
                summary: "Click the visible item".into(),
                countdown_s: 10.0,
            }))
            .unwrap();
        assert!(harness.client.snapshot().unwrap().pending_confirm.is_some());

        let cancelled = harness.client.cancel_work().unwrap();
        assert!(cancelled.pending_confirm.is_none());
        let task = cancelled.current_task.as_ref().unwrap();
        assert_eq!(task.state, "stopped");
        assert!(task.ended_at_ms.is_some());

        harness.client.speech_say("Transient answer").unwrap();
        assert_eq!(
            harness.client.snapshot().unwrap().current_answer.as_deref(),
            Some("Transient answer")
        );
        let dismissed = harness.client.dismiss_current_answer().unwrap();
        assert!(dismissed.current_answer.is_none());
        harness.finish();
    }

    #[test]
    fn escaped_stop_clears_confirmation_and_stops_speech_across_the_ui() {
        let (harness, state) = Harness::with_speech(FeatureFlags::default());
        harness
            .client
            .set_speech_settings(SpeechSettings {
                enabled: true,
                engine: speech::SpeechEngineKind::System,
                voice: None,
                rate: 0.6,
            })
            .unwrap();
        harness
            .client
            .history_apply(history_event_task(9, "active", "Wait for confirmation", vec![]))
            .unwrap();
        harness
            .client
            .set_confirm(Some(ConfirmPrompt {
                id: "confirm-9".into(),
                summary: "Send the message".into(),
                countdown_s: 15.0,
            }))
            .unwrap();
        harness.client.speech_say("The current answer").unwrap();
        eventually(|| state.spoken.lock().unwrap().len() == 1);
        let stops = state.stops.load(Ordering::SeqCst);

        harness.client.history_apply(HostEvent::Stopped).unwrap();
        let snapshot = harness.client.snapshot().unwrap();
        assert!(snapshot.pending_confirm.is_none());
        assert_eq!(
            snapshot.current_task.as_ref().map(|task| task.state.as_str()),
            Some("stopped")
        );
        eventually(|| state.stops.load(Ordering::SeqCst) > stops);
        harness.finish();
    }

    #[test]
    fn open_shortcut_requests_focus_of_the_home_task_box() {
        let harness = Harness::new(FeatureFlags::default());
        let before = harness.client.snapshot().unwrap().command_box_requests;
        harness.client.open_command_box().unwrap();
        assert_eq!(harness.client.snapshot().unwrap().command_box_requests, before + 1);
        eventually(|| {
            harness
                .sink
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.kind == "command_box_focus")
        });
        harness.finish();
    }

    #[test]
    fn data_recipient_changes_invalidate_consent_and_are_listed_in_the_ui() {
        let harness = Harness::new(FeatureFlags::default());
        let initial = harness
            .client
            .set_disclosure(vec!["planner:google".into()], vec!["planner:google".into()], true)
            .unwrap();
        assert!(initial.consented);
        assert_eq!(initial.disclosure_recipients, vec!["planner:google"]);

        let changed = harness
            .client
            .set_disclosure(
                vec!["live:openai".into(), "planner:google".into()],
                vec!["planner:google".into()],
                false,
            )
            .unwrap();
        assert!(!changed.consented);
        assert!(!changed.screen_shared);
        assert!(changed.consent_required);
        assert_eq!(changed.disclosure_recipients, vec!["live:openai", "planner:google"]);
        assert_eq!(changed.disclosure_accepted_recipients, vec!["planner:google"]);
        harness.finish();
    }

    #[test]
    fn permissions_persist_until_disabled_and_require_recipient_coverage() {
        let harness = Harness::new(FeatureFlags::default());
        let recipients = vec!["planner:google".to_string()];
        let accepted = vec!["planner:google".to_string()];
        let pending = harness
            .client
            .set_permissions(
                permissions_store::PermissionSettings {
                    configured: true,
                    screen_share: true,
                    microphone: true,
                    drive: true,
                    live: true,
                },
                false,
                recipients.clone(),
                Vec::new(),
            )
            .unwrap();
        assert!(!pending.screen_shared);
        assert!(pending.consent_required);
        assert!(!pending.drive_consented);
        assert!(!pending.live_consented);

        let enabled = harness
            .client
            .set_permissions(
                permissions_store::PermissionSettings {
                    configured: true,
                    screen_share: true,
                    microphone: true,
                    drive: true,
                    live: true,
                },
                true,
                recipients.clone(),
                accepted.clone(),
            )
            .unwrap();
        assert!(enabled.screen_shared);
        assert!(enabled.drive_consented);
        assert!(enabled.live_consented);

        let disabled = harness
            .client
            .set_permissions(
                permissions_store::PermissionSettings {
                    configured: true,
                    screen_share: false,
                    microphone: true,
                    drive: true,
                    live: true,
                },
                true,
                recipients,
                accepted,
            )
            .unwrap();
        assert!(!disabled.screen_shared);
        assert!(!disabled.drive_consented);
        assert!(!disabled.live_consented);
        harness.finish();
    }

    #[test]
    fn persistent_permissions_stay_off_until_reenabled_and_gate_voice_and_live() {
        let harness = Harness::new(FeatureFlags::default());
        let recipients = vec!["planner:google".to_string()];
        let accepted = vec!["planner:google".to_string()];
        let configured = permissions_store::PermissionSettings {
            configured: true,
            screen_share: true,
            microphone: true,
            drive: true,
            live: true,
        };
        let enabled = harness
            .client
            .set_permissions(configured, true, recipients.clone(), accepted.clone())
            .unwrap();
        assert!(enabled.screen_shared);
        assert!(enabled.live_consented);
        harness.client.session_status(true, None).unwrap();
        harness.client.voice_start().unwrap();
        assert!(harness.client.snapshot().unwrap().voice_input_active);

        let microphone_off = permissions_store::PermissionSettings {
            microphone: false,
            ..configured
        };
        let muted = harness
            .client
            .set_permissions(microphone_off, true, recipients.clone(), accepted.clone())
            .unwrap();
        assert!(muted.screen_shared);
        assert!(!muted.voice_input_active);
        assert!(!muted.live_consented);
        assert!(harness.client.voice_start().is_err());

        let screen_off = permissions_store::PermissionSettings {
            configured: true,
            screen_share: false,
            microphone: true,
            drive: true,
            live: true,
        };
        let disabled = harness
            .client
            .set_permissions(screen_off, true, recipients.clone(), accepted.clone())
            .unwrap();
        assert!(!disabled.screen_shared);
        let still_disabled = harness.client.set_disclosure(recipients, accepted, true).unwrap();
        assert!(!still_disabled.screen_shared);
        assert!(!still_disabled.drive_consented);
        assert!(!still_disabled.live_consented);
        harness.finish();
    }

    #[test]
    fn rejected_api_key_errors_never_echo_the_credential() {
        let harness = Harness::new(FeatureFlags::default());
        let marker = "SENTINEL-credential-73d1";
        let before = harness.client.snapshot().unwrap();

        let error = harness.client.set_speech_api_key(format!("{marker}\r\n")).unwrap_err();

        assert_eq!(error, "API key format is invalid");
        assert!(!error.contains(marker));
        assert_eq!(
            harness.client.snapshot().unwrap().speech.openai_configured,
            before.speech.openai_configured
        );
        harness.finish();
    }

    #[test]
    fn reply_voice_rejects_missing_voices_and_forwards_an_installed_selection() {
        let (harness, state) = Harness::with_speech(FeatureFlags::default());
        let before = harness.client.snapshot().unwrap();
        assert!(!before.speech.voices.is_empty());
        let invalid = harness
            .client
            .set_speech_settings(SpeechSettings {
                enabled: true,
                engine: speech::SpeechEngineKind::System,
                voice: Some("missing-freefall-voice".into()),
                rate: 0.5,
            })
            .unwrap_err();
        assert!(invalid.contains("unavailable for this engine"));

        let selected = before.speech.voices[0].id.clone();
        let enabled = harness
            .client
            .set_speech_settings(SpeechSettings {
                enabled: true,
                engine: speech::SpeechEngineKind::System,
                voice: Some(selected.clone()),
                rate: 0.5,
            })
            .unwrap();
        assert_eq!(enabled.speech.voice.as_deref(), Some(selected.as_str()));
        assert_eq!(enabled.speech.voices.len(), before.speech.voices.len());
        harness.client.speech_say("selected-voice").unwrap();
        eventually(|| !state.voices.lock().unwrap().is_empty());
        assert_eq!(
            state.voices.lock().unwrap().last().unwrap().as_deref(),
            Some(selected.as_str())
        );
        harness.finish();
    }

    #[test]
    fn consent_state_is_owned_by_the_controller_and_published() {
        let harness = Harness::new(FeatureFlags::default());
        let before = harness.client.snapshot().unwrap();
        assert!(!before.screen_shared);

        let pending = harness.client.request_consent().unwrap();
        assert!(pending.consent_required);
        assert!(!pending.screen_shared);

        let approved = harness.client.approve_consent().unwrap();
        assert!(approved.consented && approved.screen_shared);
        assert_eq!(approved.revision, pending.revision + 1);
        let events = harness.sink.0.lock().unwrap();
        assert_eq!(events.last().unwrap().kind, "consent_approved");
        assert_eq!(events.last().unwrap().snapshot, approved);
        drop(events);
        harness.finish();
    }

    #[test]
    fn requirements_are_independent_and_unknown_flags_fail_closed() {
        let flags = FeatureFlags::parse(Some("live_duplex,history_v2")).unwrap();
        assert!(flags.live_duplex && !flags.rich_overlay && flags.history_v2);
        assert!(FeatureFlags::parse(Some("live_duplex,unknown")).is_err());
        assert_eq!(FeatureFlags::parse(None).unwrap(), FeatureFlags::default());

        let harness = Harness::new(flags);
        assert!(harness.client.require_feature(|value| value.live_duplex).is_ok());
        assert!(harness.client.require_feature(|value| value.rich_overlay).is_err());
        harness.finish();
    }

    #[test]
    fn disabled_live_and_history_are_inert_and_re_enabling_restores_prior_history() {
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!("freefall-feature-toggle-{}-{sequence}", std::process::id()));
        let log = directory.join("controller.log");
        let history = directory.join("history.json");
        let enabled = FeatureFlags {
            live_duplex: true,
            rich_overlay: false,
            history_v2: true,
        };

        let worker = ControllerWorker::start(
            initial_snapshot(None, enabled),
            log.clone(),
            history.clone(),
            Arc::new(crate::testing::FakeClock::new(10)),
            Arc::new(FakeSink::default()),
            audio_factory(),
        )
        .unwrap();
        let client = worker.client();
        client
            .history_apply(HostEvent::Connected {
                session: "kept-session".into(),
                brain: "fake".into(),
                disclosure: "test".into(),
            })
            .unwrap();
        client
            .history_apply(history_event_task(
                1,
                "done",
                "history kept across feature disable",
                vec![],
            ))
            .unwrap();
        worker.shutdown().unwrap();
        let saved_before = std::fs::read(&history).unwrap();

        let opened = Arc::new(AtomicU64::new(0));
        let opened_by_factory = opened.clone();
        let factory: crate::audio::AudioFactory = Arc::new(move || {
            opened_by_factory.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(crate::testing::FakeAudioDevice::default()))
        });
        let disabled = FeatureFlags::disabled();
        let worker = ControllerWorker::start(
            initial_snapshot(None, disabled),
            log.clone(),
            history.clone(),
            Arc::new(crate::testing::FakeClock::new(20)),
            Arc::new(FakeSink::default()),
            factory,
        )
        .unwrap();
        let client = worker.client();
        client
            .history_apply(history_event_task(
                2,
                "done",
                "must not reach disk while disabled",
                vec![],
            ))
            .unwrap();
        assert!(client.history_list("").unwrap().is_empty());
        client.live_start().unwrap();
        client.live_consent().unwrap();
        client
            .live_state(freefall_protocol::LiveState {
                on: true,
                provider: Some("disabled-fake".into()),
                fps: Some(2.0),
                audio_rate: Some(24_000),
                error: None,
            })
            .unwrap();
        assert_eq!(
            opened.load(Ordering::SeqCst),
            0,
            "disabled Live opened an audio backend"
        );
        worker.shutdown().unwrap();
        assert_eq!(
            std::fs::read(&history).unwrap(),
            saved_before,
            "disabled history modified the existing archive"
        );

        let worker = ControllerWorker::start(
            initial_snapshot(None, enabled),
            log,
            history,
            Arc::new(crate::testing::FakeClock::new(30)),
            Arc::new(FakeSink::default()),
            audio_factory(),
        )
        .unwrap();
        let restored = worker.client().history_list("").unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].title, "history kept across feature disable");
        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn unconsented_live_never_reaches_the_session_worker() {
        let mut snapshot = initial_snapshot(None, FeatureFlags::default());
        snapshot.live_consented = false;
        snapshot.live.phase = live::LivePhase::AwaitingConsent;
        assert!(!live_start_reaches_session(&snapshot));
        assert!(!live_stop_reaches_session(&snapshot));

        snapshot.live_consented = true;
        snapshot.live.phase = live::LivePhase::Starting;
        assert!(live_start_reaches_session(&snapshot));
        assert!(live_stop_reaches_session(&snapshot));

        snapshot.live.phase = live::LivePhase::SilentObserving;
        assert!(live_stop_reaches_session(&snapshot));
    }

    #[test]
    fn live_resume_requires_session_consent_and_an_active_request() {
        let mut snapshot = initial_snapshot(None, FeatureFlags::default());
        snapshot.live.phase = live::LivePhase::Starting;
        snapshot.live_consented = false;
        assert!(!should_resume_live(&snapshot));

        snapshot.live_consented = true;
        assert!(should_resume_live(&snapshot));

        for phase in [
            live::LivePhase::AwaitingConsent,
            live::LivePhase::On,
            live::LivePhase::SilentObserving,
            live::LivePhase::Interrupted,
        ] {
            snapshot.live.phase = phase;
            assert!(should_resume_live(&snapshot), "{phase:?} should resume");
        }
        for phase in [live::LivePhase::Off, live::LivePhase::Failed, live::LivePhase::Stopping] {
            snapshot.live.phase = phase;
            assert!(!should_resume_live(&snapshot), "{phase:?} must not resume");
        }
    }

    fn history_event_task(id: i64, state: &str, title: &str, notes: Vec<&str>) -> HostEvent {
        HostEvent::Task {
            task_id: TaskId::Int(id),
            state: state.into(),
            title: title.into(),
            notes: notes.into_iter().map(str::to_string).collect(),
            origin: None,
        }
    }

    #[test]
    fn history_controller_persists_search_is_redacted_and_restarts_cleanly() {
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("freefall-history-controller-{}-{sequence}", std::process::id()));
        let history = directory.join("history.json");
        let log = directory.join("controller.log");
        let sink = Arc::new(FakeSink::default());
        let features = FeatureFlags {
            history_v2: true,
            ..FeatureFlags::default()
        };
        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            log.clone(),
            history.clone(),
            Arc::new(crate::testing::FakeClock::new(50)),
            sink,
            audio_factory(),
        )
        .unwrap();
        let client = worker.client();
        client
            .history_apply(HostEvent::Connected {
                session: "s".into(),
                brain: "fake".into(),
                disclosure: "test".into(),
            })
            .unwrap();
        client
            .history_apply(history_event_task(1, "active", "show settings", vec![]))
            .unwrap();
        client
            .history_apply(HostEvent::Commands(Commands {
                cmds: vec![WireCommand {
                    cmd_id: "c1".into(),
                    line: "type \"SENTINEL-controller\"".into(),
                    image: None,
                    ax_only: None,
                    seq: None,
                    frame_seq: None,
                    mode: None,
                    target: None,
                    element: None,
                    confirmed: None,
                }],
                frame_seq: None,
                turn: None,
            }))
            .unwrap();
        client
            .history_apply(HostEvent::Clock(ClockReport {
                cmd_id: "c1".into(),
                obs: Some(2.0),
                net: Some(3.0),
                inf: Some(5.0),
                line: None,
                disp: Some(7.0),
                app: Some(11.0),
                fb: Some(13.0),
            }))
            .unwrap();
        client
            .history_apply(HostEvent::CommandResult(CommandResult {
                cmd_id: "c1".into(),
                ok: true,
                at: 1.0,
                error: None,
                observed: None,
            }))
            .unwrap();
        client
            .history_apply(history_event_task(
                1,
                "done",
                "show settings",
                vec!["typed SENTINEL-controller"],
            ))
            .unwrap();

        let records = client.history_list("SHOW").unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].steps[0].clocks.total_ms(), 41.0);
        assert!(!serde_json::to_string(&records).unwrap().contains("SENTINEL-controller"));
        assert!(
            !client
                .history_log(&records[0].id)
                .unwrap()
                .contains("SENTINEL-controller")
        );
        let replay = client.history_replay(&records[0].id).unwrap();
        assert_eq!(replay.task_id, records[0].id);
        assert!(replay.replay);
        assert_eq!(replay.mode, "dry-run");
        assert!(
            !std::fs::read_to_string(&history)
                .unwrap()
                .contains("SENTINEL-controller")
        );
        worker.shutdown().unwrap();

        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            log.clone(),
            history.clone(),
            Arc::new(crate::testing::FakeClock::new(60)),
            Arc::new(FakeSink::default()),
            audio_factory(),
        )
        .unwrap();
        let restored = worker.client().history_list("").unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].state, "done");
        assert_eq!(restored[0].steps.len(), 1);
        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn history_controller_marks_unfinished_work_stopped_after_restart() {
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "freefall-history-interrupted-{}-{sequence}",
            std::process::id()
        ));
        let history = directory.join("history.json");
        let log = directory.join("controller.log");
        let features = FeatureFlags {
            history_v2: true,
            ..FeatureFlags::default()
        };
        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            log.clone(),
            history.clone(),
            Arc::new(crate::testing::FakeClock::new(100)),
            Arc::new(FakeSink::default()),
            audio_factory(),
        )
        .unwrap();
        worker
            .client()
            .history_apply(HostEvent::Connected {
                session: "s".into(),
                brain: "fake".into(),
                disclosure: "test".into(),
            })
            .unwrap();
        worker
            .client()
            .history_apply(history_event_task(9, "active", "unfinished", vec![]))
            .unwrap();
        worker.shutdown().unwrap();

        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            log,
            history,
            Arc::new(crate::testing::FakeClock::new(200)),
            Arc::new(FakeSink::default()),
            audio_factory(),
        )
        .unwrap();
        let records = worker.client().history_list("").unwrap();
        assert_eq!(records[0].state, "stopped");
        assert_eq!(records[0].ended_at_ms, Some(200));
        assert_eq!(records[0].duration_ms, Some(100));
        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn diagnostics_and_history_never_persist_task_command_confirmation_or_transcript_text() {
        let mut harness = Harness::new(FeatureFlags {
            live_duplex: true,
            rich_overlay: true,
            history_v2: true,
        });
        let title_sentinel = "REA-HISTORY-TITLE-7f50b9c4";
        let content_sentinel = "REA-CONTENT-SENTINEL-7f50b9c4: private words, audio bytes, and drawing content";

        harness
            .client
            .history_apply(HostEvent::Connected {
                session: "diagnostic-session".into(),
                brain: "fake".into(),
                disclosure: "test".into(),
            })
            .unwrap();
        harness
            .client
            .history_apply(history_event_task(1, "active", title_sentinel, vec![title_sentinel]))
            .unwrap();
        harness
            .client
            .history_apply(HostEvent::Commands(Commands {
                cmds: vec![WireCommand {
                    cmd_id: "diagnostic-command".into(),
                    line: format!("type \"{content_sentinel}\""),
                    image: None,
                    ax_only: None,
                    seq: None,
                    frame_seq: None,
                    mode: None,
                    target: None,
                    element: None,
                    confirmed: None,
                }],
                frame_seq: None,
                turn: None,
            }))
            .unwrap();
        harness
            .client
            .live_transcript(freefall_protocol::LiveTranscript {
                role: freefall_protocol::Speaker::User,
                text: content_sentinel.into(),
                is_final: Some(true),
            })
            .unwrap();
        harness
            .client
            .live_transcript(freefall_protocol::LiveTranscript {
                role: freefall_protocol::Speaker::Agent,
                text: content_sentinel.into(),
                is_final: Some(true),
            })
            .unwrap();
        harness
            .client
            .set_confirm(Some(ConfirmPrompt {
                id: "diagnostic-confirm".into(),
                summary: content_sentinel.into(),
                countdown_s: 10.0,
            }))
            .unwrap();
        harness
            .client
            .session_status(false, Some(content_sentinel.into()))
            .unwrap();
        harness.client.live_start().unwrap();
        harness.client.live_consent().unwrap();
        harness
            .client
            .live_state(freefall_protocol::LiveState {
                on: true,
                provider: Some("diagnostic-fake".into()),
                fps: Some(2.0),
                audio_rate: Some(24_000),
                error: None,
            })
            .unwrap();
        let generation = harness.client.snapshot().unwrap().live.generation;
        harness
            .client
            .live_play(generation, content_sentinel.as_bytes().to_vec())
            .unwrap();
        harness.client.live_stop().unwrap();
        harness
            .client
            .log("diagnostic_state", "history_recovery=migrated")
            .unwrap();

        harness.worker.take().unwrap().shutdown().unwrap();
        let directory = harness.log.parent().unwrap().to_path_buf();
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                files.push(path);
            }
        }
        files.sort();
        assert_eq!(files.len(), 2, "unexpected persisted files: {files:?}");
        for path in &files {
            let bytes = std::fs::read(path).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains(content_sentinel),
                "sensitive content leaked into {}: {text}",
                path.display()
            );
            if path == &harness.log {
                assert!(
                    !text.contains(title_sentinel),
                    "task title leaked into diagnostic output {}: {text}",
                    path.display()
                );
            }
        }
        let log = std::fs::read_to_string(&harness.log).unwrap();
        assert!(log.contains("diagnostic_state\thistory_recovery=migrated"));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn history_save_failure_is_reported_without_blocking_the_controller() {
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("freefall-history-blocked-{}-{sequence}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let blocked = directory.join("not-a-directory");
        std::fs::write(&blocked, b"file").unwrap();
        let history = blocked.join("history.json");
        let log = directory.join("controller.log");
        let features = FeatureFlags {
            history_v2: true,
            ..FeatureFlags::default()
        };
        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            log,
            history,
            Arc::new(crate::testing::FakeClock::new(1)),
            Arc::new(FakeSink::default()),
            audio_factory(),
        )
        .unwrap();
        let client = worker.client();
        client
            .history_apply(HostEvent::Connected {
                session: "s".into(),
                brain: "fake".into(),
                disclosure: "test".into(),
            })
            .unwrap();
        client
            .history_apply(history_event_task(1, "active", "cannot save", vec![]))
            .unwrap();
        let snapshot = client.snapshot().unwrap();
        assert!(snapshot.history_warning.is_some());
        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn live_controller_starts_audio_only_after_brain_ack_and_mutes_by_generation() {
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("freefall-live-controller-{}-{sequence}", std::process::id()));
        let device = crate::testing::FakeAudioDevice::default();
        let captured = device.clone();
        let factory: crate::audio::AudioFactory = Arc::new(move || Ok(Box::new(captured.clone())));
        let features = FeatureFlags {
            live_duplex: true,
            ..FeatureFlags::default()
        };
        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(crate::testing::FakeClock::new(10)),
            Arc::new(FakeSink::default()),
            factory,
        )
        .unwrap();
        let client = worker.client();

        let waiting = client.live_start().unwrap();
        assert_eq!(waiting.live.phase, live::LivePhase::AwaitingConsent);
        let starting = client.live_consent().unwrap();
        assert_eq!(starting.live.phase, live::LivePhase::Starting);
        assert!(!device.counters().2, "capture must wait for brain acknowledgement");

        client
            .live_state(freefall_protocol::LiveState {
                on: true,
                provider: Some("fake".into()),
                fps: Some(2.0),
                audio_rate: Some(24_000),
                error: None,
            })
            .unwrap();
        let active = client.snapshot().unwrap();
        assert_eq!(active.live.phase, live::LivePhase::SilentObserving);
        device.open_capture();
        device.open_render();

        device.push_capture(vec![1, 0, 2, 0]);
        assert_eq!(client.live_input().unwrap(), Some(vec![1, 0, 2, 0]));
        client.live_play(active.live.generation, vec![3, 0, 4, 0]).unwrap();
        assert_eq!(device.next_output(), Some(vec![3, 0, 4, 0]));

        let before = client.snapshot().unwrap().live.generation;
        client
            .live_activity(freefall_protocol::LiveActivity {
                who: freefall_protocol::Speaker::Agent,
                active: false,
                interrupted: Some(true),
            })
            .unwrap();
        let interrupted = client.snapshot().unwrap();
        assert_eq!(interrupted.live.phase, live::LivePhase::Interrupted);
        assert!(interrupted.live.generation > before);
        assert_eq!(device.next_output(), None);
        assert!(client.live_play(before, vec![8, 0]).is_err());
        client.live_play(interrupted.live.generation, vec![9, 0]).unwrap();
        assert_eq!(device.next_output(), Some(vec![9, 0]));

        let stopping = client.live_stop().unwrap();
        assert_eq!(stopping.live.phase, live::LivePhase::Stopping);
        assert_eq!(device.next_output(), None);
        assert!(!device.counters().2 && !device.counters().3);
        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn push_to_talk_audio_requires_consent_connection_and_releases_the_endpoints() {
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("freefall-voice-controller-{}-{sequence}", std::process::id()));
        let device = crate::testing::FakeAudioDevice::default();
        let captured = device.clone();
        let opens = Arc::new(AtomicU64::new(0));
        let factory_opens = opens.clone();
        let factory: crate::audio::AudioFactory = Arc::new(move || {
            factory_opens.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(captured.clone()))
        });
        let worker = ControllerWorker::start(
            initial_snapshot(
                None,
                FeatureFlags {
                    live_duplex: true,
                    ..FeatureFlags::default()
                },
            ),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(crate::testing::FakeClock::new(10)),
            Arc::new(FakeSink::default()),
            factory,
        )
        .unwrap();
        let client = worker.client();
        assert!(client.voice_start().is_err());
        assert_eq!(opens.load(Ordering::SeqCst), 0);

        client.request_consent().unwrap();
        client.approve_consent().unwrap();
        assert!(client.voice_start().is_err(), "an unconnected session opened audio");
        assert_eq!(opens.load(Ordering::SeqCst), 0);

        client.session_status(true, None).unwrap();
        client.voice_start().unwrap();
        assert_eq!(opens.load(Ordering::SeqCst), 1);
        device.open_capture();
        device.open_render();
        device.push_capture(vec![1, 0, 2, 0]);
        assert_eq!(client.live_input().unwrap(), Some(vec![1, 0, 2, 0]));

        client.voice_stop().unwrap();
        assert_eq!(device.next_output(), None);
        assert!(!device.counters().2 && !device.counters().3);
        assert_eq!(client.live_input().unwrap(), None);
        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    #[ignore = "release soak; run explicitly with --ignored"]
    fn live_controller_soak_keeps_audio_and_worker_resources_bounded() {
        let seconds = std::env::var("FREEFALL_SOAK_SECONDS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(1_800);
        assert!(seconds > 0, "soak duration must be positive");
        let duration = std::time::Duration::from_secs(seconds);
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!("freefall-live-soak-{}-{sequence}", std::process::id()));
        let device = crate::testing::FakeAudioDevice::default();
        let captured = device.clone();
        let factory: crate::audio::AudioFactory = Arc::new(move || Ok(Box::new(captured.clone())));
        let features = FeatureFlags {
            live_duplex: true,
            ..FeatureFlags::default()
        };
        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(crate::testing::FakeClock::new(10)),
            Arc::new(FakeSink::default()),
            factory,
        )
        .unwrap();
        let client = worker.client();
        client.live_start().unwrap();
        client.live_consent().unwrap();
        client
            .live_state(freefall_protocol::LiveState {
                on: true,
                provider: Some("fake-soak".into()),
                fps: Some(2.0),
                audio_rate: Some(24_000),
                error: None,
            })
            .unwrap();
        device.open_capture();
        device.open_render();

        let started = std::time::Instant::now();
        let warmup = std::cmp::min(duration / 4, std::time::Duration::from_secs(2));
        let mut tick = 0u64;
        while started.elapsed() < warmup {
            device.push_capture(vec![0u8; 960]);
            let _ = client.live_input().unwrap();
            client
                .live_play(client.snapshot().unwrap().live.generation, vec![0u8; 960])
                .unwrap();
            let _ = device.next_output();
            tick = tick.saturating_add(1);
            thread::sleep(std::time::Duration::from_millis(20));
        }

        let baseline = process_metrics();
        let mut peak_private = baseline.0;
        let mut peak_handles = baseline.1;
        let mut peak_threads = baseline.2;
        while started.elapsed() < duration {
            device.push_capture(vec![0u8; 960]);
            let _ = client.live_input().unwrap();
            let generation = client.snapshot().unwrap().live.generation;
            client.live_play(generation, vec![0u8; 960]).unwrap();
            let _ = device.next_output();
            if tick % 1_500 == 0 {
                client
                    .live_activity(freefall_protocol::LiveActivity {
                        who: freefall_protocol::Speaker::Agent,
                        active: false,
                        interrupted: Some(true),
                    })
                    .unwrap();
                thread::sleep(std::time::Duration::from_millis(2));
                device.next_output().unwrap_or_else(|| Vec::new());
            }
            tick = tick.saturating_add(1);
            if tick % 1_500 == 0 {
                let sample = process_metrics();
                peak_private = peak_private.max(sample.0);
                peak_handles = peak_handles.max(sample.1);
                peak_threads = peak_threads.max(sample.2);
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }

        let ending = process_metrics();
        peak_private = peak_private.max(ending.0);
        peak_handles = peak_handles.max(ending.1);
        peak_threads = peak_threads.max(ending.2);
        client.live_stop().unwrap();
        assert_eq!(device.next_output(), None);
        let (_, _, capture_open, render_open) = device.counters();
        assert!(!capture_open && !render_open);

        let mib = 1024 * 1024;
        assert!(
            peak_private <= baseline.0 + 48 * mib,
            "private memory grew from {} to {} bytes over {} seconds",
            baseline.0,
            peak_private,
            seconds
        );
        assert!(
            peak_handles <= baseline.1 + 16,
            "handle count grew from {} to {} over {} seconds",
            baseline.1,
            peak_handles,
            seconds
        );
        assert!(
            peak_threads <= baseline.2 + 4,
            "thread count grew from {} to {} over {} seconds",
            baseline.2,
            peak_threads,
            seconds
        );
        eprintln!(
            "live soak passed: seconds={seconds}; private_bytes={}->{}; handles={}->{}; threads={}->{}",
            baseline.0, peak_private, baseline.1, peak_handles, baseline.2, peak_threads
        );
        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn live_disconnect_clears_audio_and_rejects_the_previous_generation() {
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("freefall-live-disconnect-{}-{sequence}", std::process::id()));
        let device = crate::testing::FakeAudioDevice::default();
        let captured = device.clone();
        let factory: crate::audio::AudioFactory = Arc::new(move || Ok(Box::new(captured.clone())));
        let features = FeatureFlags {
            live_duplex: true,
            ..FeatureFlags::default()
        };
        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(crate::testing::FakeClock::new(20)),
            Arc::new(FakeSink::default()),
            factory,
        )
        .unwrap();
        let client = worker.client();

        client.live_start().unwrap();
        client.live_consent().unwrap();
        client
            .live_state(freefall_protocol::LiveState {
                on: true,
                provider: Some("fake".into()),
                fps: Some(2.0),
                audio_rate: Some(24_000),
                error: None,
            })
            .unwrap();
        let active = client.snapshot().unwrap();
        device.open_capture();
        device.open_render();
        client.live_play(active.live.generation, vec![3, 0, 4, 0]).unwrap();
        assert_eq!(device.next_output(), Some(vec![3, 0, 4, 0]));

        client
            .audio_diagnostic("capture_recovering", "endpoint unplugged")
            .unwrap();
        let recovering = client.snapshot().unwrap();
        assert_eq!(recovering.live.generation, active.live.generation);
        assert!(recovering.audio_status.as_deref().unwrap().contains("reconnecting"));
        client.live_play(active.live.generation, vec![5, 0]).unwrap();
        assert_eq!(device.next_output(), Some(vec![5, 0]));

        client.live_disconnected("socket closed").unwrap();
        let failed = client.snapshot().unwrap();
        assert_eq!(failed.live.phase, live::LivePhase::Failed);
        assert!(failed.live.generation > active.live.generation);
        assert_eq!(device.next_output(), None);
        assert!(client.live_play(active.live.generation, vec![6, 0]).is_err());

        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn live_brain_ack_without_consent_never_opens_the_audio_device() {
        let sequence = NEXT_HARNESS.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!("freefall-live-consent-{}-{sequence}", std::process::id()));
        let opens = Arc::new(AtomicU64::new(0));
        let factory_opens = opens.clone();
        let factory: crate::audio::AudioFactory = Arc::new(move || {
            factory_opens.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(crate::testing::FakeAudioDevice::default()))
        });
        let features = FeatureFlags {
            live_duplex: true,
            ..FeatureFlags::default()
        };
        let worker = ControllerWorker::start(
            initial_snapshot(None, features),
            directory.join("controller.log"),
            directory.join("history.json"),
            Arc::new(crate::testing::FakeClock::new(30)),
            Arc::new(FakeSink::default()),
            factory,
        )
        .unwrap();
        let client = worker.client();

        let waiting = client.live_start().unwrap();
        assert_eq!(waiting.live.phase, live::LivePhase::AwaitingConsent);
        client
            .live_state(freefall_protocol::LiveState {
                on: true,
                provider: Some("fake".into()),
                fps: Some(2.0),
                audio_rate: Some(24_000),
                error: None,
            })
            .unwrap();
        let after_premature = client.snapshot().unwrap();
        assert_eq!(after_premature.live.phase, live::LivePhase::AwaitingConsent);
        assert_eq!(opens.load(Ordering::SeqCst), 0);
        assert_eq!(after_premature.live.generation, waiting.live.generation);

        client.live_consent().unwrap();
        assert_eq!(opens.load(Ordering::SeqCst), 0);
        client
            .live_state(freefall_protocol::LiveState {
                on: true,
                provider: Some("fake".into()),
                fps: Some(2.0),
                audio_rate: Some(24_000),
                error: None,
            })
            .unwrap();
        assert_eq!(opens.load(Ordering::SeqCst), 1);

        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn backend_events_never_contain_media_or_credentials() {
        let sink = Arc::new(FakeSink::default());
        let log = std::env::temp_dir().join(format!("freefall-event-shape-{}.log", std::process::id()));
        let history = log.with_extension("json");
        let worker = ControllerWorker::start(
            initial_snapshot(None, FeatureFlags::default()),
            log.clone(),
            history.clone(),
            Arc::new(crate::testing::FakeClock::new(42)),
            sink.clone(),
            audio_factory(),
        )
        .unwrap();
        let client = worker.client();
        client.set_hotkey(true).unwrap();
        let event = sink.0.lock().unwrap().last().cloned().unwrap();
        let value = serde_json::to_value(event).unwrap();
        let text = value.to_string();
        assert!(text.contains("protocolVersion") && text.contains("revision"));
        for forbidden in ["pcm", "jpeg", "png", "apiKey", "password", "samples", "frameData"] {
            assert!(!text.contains(forbidden), "unexpected field {forbidden}: {text}");
        }
        worker.shutdown().unwrap();
        let _ = std::fs::remove_file(log);
        let _ = std::fs::remove_file(history);
    }

    #[test]
    fn teaching_progress_is_published_to_the_ui_snapshot() {
        let harness = Harness::new(FeatureFlags {
            rich_overlay: true,
            ..FeatureFlags::default()
        });
        let ui = session::TeachingUi {
            active: true,
            step: Some(3),
            position: 2,
            total: 4,
        };
        harness.client.teaching_ui(ui).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if harness.client.snapshot().unwrap().teaching == ui {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(harness.client.snapshot().unwrap().teaching, ui);
        assert!(
            harness
                .sink
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.kind == "teaching" && event.snapshot.teaching == ui)
        );
        harness.finish();
    }

    #[test]
    fn demo_planner_is_limited_to_guide_or_dry_run() {
        assert_eq!(effective_planner_mode(Some(ModelProvider::Demo), "drive"), "dry-run");
        assert_eq!(
            effective_planner_mode(Some(ModelProvider::Demo), "background"),
            "dry-run"
        );
        assert_eq!(effective_planner_mode(Some(ModelProvider::Demo), "guide"), "guide");
        assert_eq!(effective_planner_mode(Some(ModelProvider::Demo), "dry-run"), "dry-run");
        assert_eq!(effective_planner_mode(Some(ModelProvider::OpenAi), "drive"), "drive");
    }

    #[test]
    fn demo_connection_settings_keep_private_scope_but_use_the_effective_mode() {
        let requested = ConnectionSettings {
            url: DEFAULT_BRAIN_URL.into(),
            mode: "background".into(),
            private: Some("notepad".into()),
        };
        let demo = apply_effective_planner_mode(Some(ModelProvider::Demo), requested.clone());
        assert_eq!(demo.mode, "dry-run");
        assert_eq!(demo.url, requested.url);
        assert_eq!(
            demo.private, requested.private,
            "the target app remains a capture/input scope, not the work mode"
        );

        let guide = apply_effective_planner_mode(
            Some(ModelProvider::Demo),
            ConnectionSettings {
                mode: "guide".into(),
                ..requested.clone()
            },
        );
        assert_eq!(guide.mode, "guide");

        let real = apply_effective_planner_mode(Some(ModelProvider::OpenAi), requested);
        assert_eq!(real.mode, "background");
    }

    #[test]
    fn saved_connection_mode_is_normalized_for_planner_and_safety_fallbacks() {
        let background = ConnectionSettings {
            url: DEFAULT_BRAIN_URL.into(),
            mode: "background".into(),
            private: None,
        };
        assert_eq!(
            normalized_connection_mode(Some(ModelProvider::Demo), &background, true),
            "dry-run"
        );
        assert_eq!(
            normalized_connection_mode(Some(ModelProvider::OpenAi), &background, true),
            "dry-run",
            "background mode without a target application must fall back safely"
        );
        let scoped = ConnectionSettings {
            private: Some("notepad".into()),
            ..background.clone()
        };
        assert_eq!(
            normalized_connection_mode(Some(ModelProvider::Demo), &scoped, true),
            "dry-run"
        );
        assert_eq!(
            normalized_connection_mode(Some(ModelProvider::OpenAi), &scoped, true),
            "background"
        );

        let drive = ConnectionSettings {
            mode: "drive".into(),
            private: None,
            ..background
        };
        assert_eq!(
            normalized_connection_mode(Some(ModelProvider::OpenAi), &drive, false),
            "dry-run",
            "Drive without explicit consent must not be restored"
        );
        assert_eq!(
            normalized_connection_mode(Some(ModelProvider::OpenAi), &drive, true),
            "drive"
        );
        assert_eq!(
            normalized_connection_mode(Some(ModelProvider::Demo), &drive, true),
            "dry-run"
        );

        let guide = ConnectionSettings {
            url: DEFAULT_BRAIN_URL.into(),
            mode: "guide".into(),
            private: None,
        };
        assert_eq!(
            normalized_connection_mode(Some(ModelProvider::Demo), &guide, false),
            "guide"
        );
    }

    #[test]
    fn session_snapshot_publishes_the_effective_mode_to_the_ui() {
        let harness = Harness::new(FeatureFlags::default());
        assert_eq!(harness.client.snapshot().unwrap().session_mode, "dry-run");

        harness
            .client
            .session_status_with_mode(true, "background", None)
            .unwrap();
        let snapshot = harness.client.snapshot().unwrap();
        assert_eq!(snapshot.session_mode, "background");
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["sessionMode"], "background");

        harness.client.session_status_with_mode(false, "dry-run", None).unwrap();
        assert_eq!(harness.client.snapshot().unwrap().session_mode, "dry-run");
        harness.finish();
    }

    #[test]
    fn noop_sink_and_system_clock_are_safe_fallbacks() {
        NoopEventSink.publish(BackendEvent {
            protocol_version: runtime::PROTOCOL_VERSION,
            revision: 0,
            kind: "test".into(),
            snapshot: initial_snapshot(None, FeatureFlags::default()),
        });
        assert!(SystemClock.unix_millis() > 0);
    }

    #[test]
    fn provider_health_is_sequenced_and_cleared_on_recovery_or_new_submit() {
        use crate::provider_health::ProviderIssue;

        let harness = Harness::new(FeatureFlags::default());
        harness.client.provider_health(Some(ProviderIssue::InvalidKey)).unwrap();
        let first = harness.client.snapshot().unwrap().provider_health.unwrap();
        assert_eq!(first.kind, "invalidKey");
        assert!(!first.retryable);
        assert!(first.can_open_settings);
        assert_eq!(first.sequence, 1);

        let json = serde_json::to_string(&first).unwrap();
        assert!(json.contains("\"canOpenSettings\":true"));
        assert!(!json.contains("api.openai.com"));

        harness.client.provider_health(Some(ProviderIssue::InvalidKey)).unwrap();
        let repeated = harness.client.snapshot().unwrap().provider_health.unwrap();
        assert_eq!(repeated.sequence, 2, "a repeated failure must still notify the UI");

        harness
            .client
            .session_status(true, Some("HTTP 401 from api.openai.com".into()))
            .unwrap();
        harness.client.provider_health(Some(ProviderIssue::Network)).unwrap();
        assert!(harness.client.snapshot().unwrap().provider_health.unwrap().retryable);
        harness.client.session_status(true, None).unwrap();
        let recovered = harness.client.snapshot().unwrap();
        assert!(recovered.provider_health.is_none());
        assert!(recovered.session_error.is_none());

        harness
            .client
            .session_status(true, Some("stale task error".into()))
            .unwrap();
        harness
            .client
            .provider_health(Some(ProviderIssue::RateLimited))
            .unwrap();
        harness.client.clear_session_error().unwrap();
        let submitted = harness.client.snapshot().unwrap();
        assert!(submitted.provider_health.is_none());
        assert!(submitted.session_error.is_none());
        assert!(
            harness
                .sink
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.kind == "provider_health" && event.snapshot.provider_health.is_some())
        );
        harness.finish();
    }

    #[test]
    fn orb_voice_obeys_consent_connection_and_live_boundaries() {
        let harness = Harness::new(FeatureFlags::default());
        assert!(harness.client.set_orb_voice(true).is_err());

        harness.client.request_consent().unwrap();
        harness.client.approve_consent().unwrap();
        assert!(
            harness.client.set_orb_voice(true).is_err(),
            "orb voice must not start before the session is connected"
        );
        assert!(!harness.client.snapshot().unwrap().orb_voice_down);

        harness.client.session_status(true, None).unwrap();
        assert!(
            harness.client.snapshot().unwrap().permissions.microphone,
            "initial consent enables persistent microphone access"
        );
        harness
            .client
            .set_permissions(
                permissions_store::PermissionSettings {
                    configured: true,
                    screen_share: true,
                    microphone: false,
                    drive: false,
                    live: false,
                },
                true,
                Vec::new(),
                Vec::new(),
            )
            .unwrap();
        let blocked = harness.client.set_orb_voice(true);
        assert!(
            blocked.is_err(),
            "PTT must be blocked until the microphone permission is enabled"
        );
        let snapshot = harness.client.snapshot().unwrap();
        assert!(!snapshot.permissions.microphone);
        assert!(!snapshot.orb_voice_down);
        assert!(
            harness.client.voice_start().is_err(),
            "PTT audio must not open while microphone permission is disabled"
        );
        harness
            .client
            .set_permissions(
                permissions_store::PermissionSettings {
                    configured: true,
                    screen_share: true,
                    microphone: true,
                    drive: false,
                    live: false,
                },
                true,
                Vec::new(),
                Vec::new(),
            )
            .unwrap();
        harness.client.session_status(true, None).unwrap();
        harness.client.set_orb_voice(true).unwrap();
        let requested = harness.client.snapshot().unwrap();
        assert!(requested.permissions.microphone);
        assert!(requested.orb_voice_down);
        assert!(!requested.hotkey_down);

        harness.client.voice_start().unwrap();
        let active = harness.client.snapshot().unwrap();
        assert!(active.orb_voice_down);
        assert!(active.voice_input_active);

        harness.client.live_start().unwrap();
        let live = harness.client.snapshot().unwrap();
        assert!(!live.orb_voice_down);
        assert!(!live.hotkey_down);
        assert!(!live.voice_input_active);
        assert!(harness.client.live_input().unwrap().is_none());
        assert!(
            harness.client.set_orb_voice(true).is_err(),
            "Live must retain exclusive ownership of the audio endpoints"
        );
        harness.finish();
    }

    #[test]
    fn orb_source_is_independent_from_shortcut_but_cancel_and_disconnect_clear_both() {
        let harness = Harness::new(FeatureFlags::default());
        harness.client.request_consent().unwrap();
        harness.client.approve_consent().unwrap();
        harness.client.session_status(true, None).unwrap();

        harness.client.set_hotkey(true).unwrap();
        harness.client.set_orb_voice(true).unwrap();
        harness.client.voice_start().unwrap();
        harness.client.set_orb_voice(false).unwrap();
        let shortcut_only = harness.client.snapshot().unwrap();
        assert!(shortcut_only.hotkey_down);
        assert!(!shortcut_only.orb_voice_down);
        assert!(shortcut_only.voice_input_active);

        harness.client.set_orb_voice(true).unwrap();
        harness.client.set_hotkey(false).unwrap();
        let orb_only = harness.client.snapshot().unwrap();
        assert!(!orb_only.hotkey_down);
        assert!(orb_only.orb_voice_down);
        assert!(orb_only.voice_input_active);

        harness.client.cancel_work().unwrap();
        let cancelled = harness.client.snapshot().unwrap();
        assert!(!cancelled.hotkey_down);
        assert!(!cancelled.orb_voice_down);
        assert!(!cancelled.voice_input_active);
        assert!(harness.client.live_input().unwrap().is_none());

        harness.client.set_hotkey(true).unwrap();
        harness.client.set_orb_voice(true).unwrap();
        harness.client.voice_start().unwrap();
        harness
            .client
            .session_status(false, Some("network lost".into()))
            .unwrap();
        let disconnected = harness.client.snapshot().unwrap();
        assert!(!disconnected.hotkey_down);
        assert!(!disconnected.orb_voice_down);
        assert!(!disconnected.voice_input_active);
        assert!(harness.client.live_input().unwrap().is_none());
        harness.finish();
    }
}
