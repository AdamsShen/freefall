use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::credentials;

const MAX_QUEUE_ITEMS: usize = 8;
const MAX_TEXT_CHARS: usize = 4_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechEngineKind {
    #[default]
    System,
    Openai,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SpeechSettings {
    pub enabled: bool,
    pub engine: SpeechEngineKind,
    pub voice: Option<String>,
    pub rate: f64,
}

impl Default for SpeechSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            engine: SpeechEngineKind::System,
            voice: None,
            rate: 0.5,
        }
    }
}

impl SpeechSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !self.rate.is_finite() || !(0.0..=1.0).contains(&self.rate) {
            return Err("speech rate must be between 0 and 1".into());
        }
        if self.voice.as_deref().is_some_and(|voice| voice.trim().is_empty()) {
            return Err("speech voice id cannot be empty".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechVoice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechUi {
    pub enabled: bool,
    pub engine: SpeechEngineKind,
    pub voice: Option<String>,
    pub rate: f64,
    pub openai_configured: bool,
    pub status: String,
    pub error: Option<String>,
    pub voices: Vec<SpeechVoice>,
}

impl Default for SpeechUi {
    fn default() -> Self {
        Self::from_settings(&SpeechSettings::default())
    }
}

impl SpeechUi {
    pub fn from_settings(settings: &SpeechSettings) -> Self {
        Self {
            enabled: settings.enabled,
            engine: settings.engine,
            voice: settings.voice.clone(),
            rate: settings.rate,
            openai_configured: false,
            status: if settings.enabled { "ready" } else { "disabled" }.into(),
            error: None,
            voices: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechStatus {
    Ready,
    Speaking,
    Error,
}

impl SpeechStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Speaking => "speaking",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechEvent {
    pub status: SpeechStatus,
    pub error: Option<String>,
}

pub trait SpeechEngine: Send {
    fn speak(&mut self, text: &str, rate: f64, voice: Option<&str>) -> Result<(), String>;
    fn is_speaking(&mut self) -> Result<bool, String>;
    fn stop(&mut self) -> Result<(), String>;
}

trait PcmSink: Send {
    fn can_accept(&mut self) -> bool;
    fn write(&mut self, pcm: Vec<u8>) -> Result<(), String>;
    fn is_playing(&mut self) -> bool;
    fn stop(&mut self);
}

type PcmSinkFactory = Arc<dyn Fn() -> Result<Box<dyn PcmSink>, String> + Send + Sync>;

pub type SpeechFactory = Arc<dyn Fn(SpeechEngineKind) -> Result<Box<dyn SpeechEngine>, String> + Send + Sync>;
type StatusCallback = Arc<dyn Fn(SpeechEvent) + Send + Sync>;

pub fn system_factory() -> SpeechFactory {
    Arc::new(|engine| match engine {
        SpeechEngineKind::System => Ok(Box::new(WindowsSpeechEngine::new()?)),
        SpeechEngineKind::Openai => Ok(Box::new(CloudReplyEngine::new()?)),
    })
}

pub fn openai_voices() -> Vec<SpeechVoice> {
    [
        ("alloy", "Alloy（平衡）"),
        ("ash", "Ash（清晰）"),
        ("ballad", "Ballad（柔和）"),
        ("coral", "Coral（温暖）"),
        ("echo", "Echo（沉稳）"),
        ("fable", "Fable（表达）"),
        ("nova", "Nova（轻快）"),
        ("onyx", "Onyx（低沉）"),
        ("sage", "Sage（平静）"),
        ("shimmer", "Shimmer（明亮）"),
    ]
    .into_iter()
    .map(|(id, name)| SpeechVoice {
        id: id.into(),
        name: name.into(),
    })
    .collect()
}

pub fn voices_for_engine(engine: SpeechEngineKind, system_voices: &[SpeechVoice]) -> Vec<SpeechVoice> {
    match engine {
        SpeechEngineKind::System => system_voices.to_vec(),
        SpeechEngineKind::Openai => openai_voices(),
    }
}

pub fn settings_path(history_path: &Path) -> PathBuf {
    history_path.with_extension("speech.json")
}

pub fn openai_key_configured() -> bool {
    stored_openai_key().is_some()
}

fn stored_openai_key() -> Option<String> {
    std::env::var("OPENAI_API_KEY")
        .ok()
        .and_then(|key| credentials::validate_api_key(&key).ok())
        .or_else(credentials::load_openai_key)
}

pub fn installed_voices() -> Vec<SpeechVoice> {
    #[cfg(windows)]
    {
        installed_windows_voices().unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn load_settings(path: &Path) -> SpeechSettings {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_settings(path: &Path, settings: &SpeechSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("speech settings directory: {error}"))?;
    }
    let bytes = serde_json::to_vec_pretty(settings).map_err(|error| format!("speech settings encode: {error}"))?;
    fs::write(path, bytes).map_err(|error| format!("speech settings save: {error}"))
}

pub fn update_settings(path: &Path, settings: &SpeechSettings) -> Result<SpeechSettings, String> {
    settings.validate()?;
    save_settings(path, settings)?;
    Ok(settings.clone())
}

struct SpeechJob {
    generation: u64,
    engine: SpeechEngineKind,
    text: String,
    rate: f64,
    voice: Option<String>,
}

enum SpeechCommand {
    Say(SpeechJob),
    Shutdown,
}

pub struct SpeechOutput {
    commands: SyncSender<SpeechCommand>,
    generation: Arc<AtomicU64>,
    join: Option<thread::JoinHandle<()>>,
}

impl SpeechOutput {
    pub fn start(factory: SpeechFactory, status: impl Fn(SpeechEvent) + Send + Sync + 'static) -> Result<Self, String> {
        let (commands, receiver) = mpsc::sync_channel(MAX_QUEUE_ITEMS);
        let generation = Arc::new(AtomicU64::new(0));
        let worker_generation = generation.clone();
        let status: StatusCallback = Arc::new(status);
        let join = thread::Builder::new()
            .name("freefall-speech".into())
            .spawn(move || speech_worker(receiver, worker_generation, factory, status))
            .map_err(|error| format!("speech worker: {error}"))?;
        Ok(Self {
            commands,
            generation,
            join: Some(join),
        })
    }

    pub fn say(&self, engine: SpeechEngineKind, text: &str, rate: f64, voice: Option<&str>) -> Result<(), String> {
        let text = speech_text(text).ok_or_else(|| "speech text is empty".to_string())?;
        let job = SpeechJob {
            generation: self.generation.load(Ordering::SeqCst),
            engine,
            text,
            rate,
            voice: voice.map(str::to_string),
        };
        match self.commands.try_send(SpeechCommand::Say(job)) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err("speech queue is full".into()),
            Err(TrySendError::Disconnected(_)) => Err("speech worker is unavailable".into()),
        }
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn shutdown(mut self) {
        self.stop();
        let _ = self.commands.send(SpeechCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn speech_text(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut bounded = text.chars().take(MAX_TEXT_CHARS).collect::<String>();
    if bounded.len() < text.len() {
        bounded.push('…');
    }
    Some(bounded)
}

fn speech_worker(
    commands: Receiver<SpeechCommand>,
    generation: Arc<AtomicU64>,
    factory: SpeechFactory,
    status: StatusCallback,
) {
    let mut queue = VecDeque::<SpeechJob>::new();
    let mut active: Option<SpeechJob> = None;
    let mut engine: Option<(SpeechEngineKind, Box<dyn SpeechEngine>)> = None;
    let mut shutdown = false;

    let notify = |event: SpeechEvent| status(event);
    loop {
        match commands.try_recv() {
            Ok(SpeechCommand::Say(job)) if job.generation == generation.load(Ordering::SeqCst) => {
                if queue.len() < MAX_QUEUE_ITEMS {
                    queue.push_back(job);
                }
            }
            Ok(SpeechCommand::Say(_)) => {}
            Ok(SpeechCommand::Shutdown) => shutdown = true,
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => shutdown = true,
        }

        let current_generation = generation.load(Ordering::SeqCst);
        if active.as_ref().is_some_and(|job| job.generation != current_generation) {
            if let Some((_, engine)) = engine.as_mut() {
                let _ = engine.stop();
            }
            active = None;
            queue.retain(|job| job.generation == current_generation);
            notify(SpeechEvent {
                status: SpeechStatus::Ready,
                error: None,
            });
        }

        if shutdown {
            if let Some((_, engine)) = engine.as_mut() {
                let _ = engine.stop();
            }
            break;
        }

        if active.is_none() {
            while let Some(job) = queue.pop_front() {
                if job.generation != current_generation {
                    continue;
                }
                let speech_engine = match engine.as_mut() {
                    Some((kind, engine)) if *kind == job.engine => engine,
                    _ => {
                        if let Some((_, previous)) = engine.as_mut() {
                            let _ = previous.stop();
                        }
                        match factory(job.engine) {
                            Ok(created) => {
                                engine = Some((job.engine, created));
                                &mut engine.as_mut().expect("speech engine was just created").1
                            }
                            Err(error) => {
                                notify(SpeechEvent {
                                    status: SpeechStatus::Error,
                                    error: Some(error),
                                });
                                continue;
                            }
                        }
                    }
                };
                match speech_engine.speak(&job.text, job.rate, job.voice.as_deref()) {
                    Ok(()) => {
                        notify(SpeechEvent {
                            status: SpeechStatus::Speaking,
                            error: None,
                        });
                        active = Some(job);
                    }
                    Err(error) => {
                        let _ = speech_engine.stop();
                        notify(SpeechEvent {
                            status: SpeechStatus::Error,
                            error: Some(error),
                        });
                    }
                }
                break;
            }
        }

        if active.is_some() {
            match engine.as_mut().map(|(_, engine)| engine.is_speaking()) {
                Some(Ok(true)) => {}
                Some(Ok(false)) => {
                    active = None;
                    notify(SpeechEvent {
                        status: SpeechStatus::Ready,
                        error: None,
                    });
                }
                Some(Err(error)) => {
                    if let Some((_, engine)) = engine.as_mut() {
                        let _ = engine.stop();
                    }
                    active = None;
                    notify(SpeechEvent {
                        status: SpeechStatus::Error,
                        error: Some(error),
                    });
                }
                None => active = None,
            }
        }

        match commands.recv_timeout(Duration::from_millis(10)) {
            Ok(SpeechCommand::Say(job)) if job.generation == generation.load(Ordering::SeqCst) => {
                if queue.len() < MAX_QUEUE_ITEMS {
                    queue.push_back(job);
                }
            }
            Ok(SpeechCommand::Say(_)) => {}
            Ok(SpeechCommand::Shutdown) => shutdown = true,
            Err(mpsc::RecvTimeoutError::Disconnected) => shutdown = true,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

const OPENAI_TTS_ENDPOINT: &str = "https://api.openai.com/v1/audio/speech";
const OPENAI_TTS_MODEL: &str = "gpt-4o-mini-tts";
const MAX_OPENAI_RESPONSE_CHUNK: usize = 4_800;

enum OpenAiEvent {
    Chunk(Vec<u8>),
    Complete,
    Error(String),
}

struct OpenAiSpeechEngine {
    endpoint: String,
    api_key: Option<String>,
    use_stored_key: bool,
    sink_factory: PcmSinkFactory,
    receiver: Option<Receiver<OpenAiEvent>>,
    cancel: Option<Arc<AtomicBool>>,
    sink: Option<Box<dyn PcmSink>>,
    deferred: Option<Vec<u8>>,
    leftover: Vec<u8>,
    network_done: bool,
    produced_audio: bool,
}

impl OpenAiSpeechEngine {
    fn new() -> Result<Self, String> {
        Ok(Self::new_with(
            std::env::var("FREEFALL_OPENAI_TTS_URL").unwrap_or_else(|_| OPENAI_TTS_ENDPOINT.into()),
            default_pcm_sink_factory(),
            None,
            true,
        ))
    }

    fn new_with(endpoint: String, sink_factory: PcmSinkFactory, api_key: Option<String>, use_stored_key: bool) -> Self {
        Self {
            endpoint,
            api_key,
            use_stored_key,
            sink_factory,
            receiver: None,
            cancel: None,
            sink: None,
            deferred: None,
            leftover: Vec::new(),
            network_done: false,
            produced_audio: false,
        }
    }

    fn speak(&mut self, text: &str, rate: f64, voice: Option<&str>) -> Result<(), String> {
        self.stop();
        let api_key = self
            .api_key
            .clone()
            .or_else(|| self.use_stored_key.then(stored_openai_key).flatten())
            .filter(|key| !key.is_empty())
            .ok_or_else(|| "OpenAI API key is unavailable for reply voice".to_string())?;
        let voice = voice.unwrap_or("alloy");
        if !openai_voices().iter().any(|candidate| candidate.id == voice) {
            return Err("the selected OpenAI voice is unavailable".into());
        }
        let request = serde_json::json!({
            "model": OPENAI_TTS_MODEL,
            "input": text,
            "voice": voice,
            "response_format": "pcm",
            "speed": 0.5 + rate.clamp(0.0, 1.0),
        });
        let (sender, receiver) = mpsc::sync_channel(8);
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = cancel.clone();
        let endpoint = self.endpoint.clone();
        thread::Builder::new()
            .name("freefall-openai-tts".into())
            .spawn(move || {
                let result = request_openai_tts(&endpoint, &api_key, &request, &sender, &thread_cancel);
                if !thread_cancel.load(Ordering::SeqCst) {
                    let event = match result {
                        Ok(()) => OpenAiEvent::Complete,
                        Err(error) => OpenAiEvent::Error(error),
                    };
                    let _ = sender.send(event);
                }
            })
            .map_err(|error| format!("OpenAI speech worker failed: {error}"))?;
        self.receiver = Some(receiver);
        self.cancel = Some(cancel);
        Ok(())
    }

    fn is_speaking(&mut self) -> Result<bool, String> {
        if self.receiver.is_none() {
            return Ok(false);
        }

        let Some(receiver) = self.receiver.as_ref() else {
            return Ok(false);
        };
        if self.deferred.is_none() {
            loop {
                match receiver.try_recv() {
                    Ok(OpenAiEvent::Chunk(bytes)) => {
                        self.leftover.extend_from_slice(&bytes);
                        let even = self.leftover.len() & !1;
                        if even > 0 {
                            self.deferred = Some(self.leftover.drain(..even).collect());
                        }
                        if self.deferred.is_some() {
                            break;
                        }
                    }
                    Ok(OpenAiEvent::Complete) => {
                        self.network_done = true;
                        break;
                    }
                    Ok(OpenAiEvent::Error(error)) => {
                        self.network_done = true;
                        if !self.produced_audio {
                            return Err(error);
                        }
                        return Err(format!("OpenAI speech stopped after playback began: {error}"));
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.network_done = true;
                        break;
                    }
                }
            }
        }

        if let Some(pcm) = self.deferred.take() {
            let ready = match self.sink.as_mut() {
                Some(sink) => sink.can_accept(),
                None => {
                    self.sink = Some((self.sink_factory)()?);
                    true
                }
            };
            if ready {
                let sink = self.sink.as_mut().expect("speech sink was just opened");
                sink.write(pcm)?;
                self.produced_audio = true;
            } else {
                self.deferred = Some(pcm);
            }
        }

        if let Some(sink) = self.sink.as_mut() {
            if sink.is_playing() {
                return Ok(true);
            }
            self.sink = None;
        }
        if self.network_done && self.deferred.is_none() {
            self.receiver = None;
            if !self.leftover.is_empty() {
                return Err("OpenAI speech returned malformed PCM".into());
            }
            if !self.produced_audio {
                return Err("OpenAI speech returned no audio".into());
            }
            return Ok(false);
        }
        Ok(true)
    }

    fn stop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        self.receiver = None;
        self.deferred = None;
        self.leftover.clear();
        self.network_done = false;
        self.produced_audio = false;
        if let Some(sink) = self.sink.as_mut() {
            sink.stop();
        }
        self.sink = None;
    }
}

impl Drop for OpenAiSpeechEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
struct WinHttpHandle(*mut std::ffi::c_void);

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = windows::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn parse_http_endpoint(endpoint: &str) -> Result<(bool, String, u16, String), String> {
    let (secure, rest) = if let Some(rest) = endpoint.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = endpoint.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err("OpenAI speech endpoint must use http or https".into());
    };
    let (authority, path) = rest
        .split_once('/')
        .map(|(authority, path)| (authority, format!("/{path}")))
        .unwrap_or((rest, "/".into()));
    if authority.is_empty() || authority.contains('@') {
        return Err("OpenAI speech endpoint authority is invalid".into());
    }
    let (host, port) = if let Some(host) = authority.strip_prefix('[') {
        let end = host
            .find(']')
            .ok_or_else(|| "OpenAI speech endpoint IPv6 address is invalid".to_string())?;
        let remainder = &host[end + 1..];
        let port = if let Some(port) = remainder.strip_prefix(':') {
            port.parse::<u16>()
                .map_err(|_| "OpenAI speech endpoint port is invalid".to_string())?
        } else if remainder.is_empty() {
            if secure { 443 } else { 80 }
        } else {
            return Err("OpenAI speech endpoint IPv6 suffix is invalid".into());
        };
        (host[..end].to_string(), port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        let port = port
            .parse::<u16>()
            .map_err(|_| "OpenAI speech endpoint port is invalid".to_string())?;
        (host.to_string(), port)
    } else {
        (authority.to_string(), if secure { 443 } else { 80 })
    };
    if host.is_empty() {
        return Err("OpenAI speech endpoint host is invalid".into());
    }
    Ok((secure, host, port, path))
}

#[cfg(windows)]
fn request_openai_tts_winhttp(
    endpoint: &str,
    api_key: &str,
    request: &serde_json::Value,
    sender: &SyncSender<OpenAiEvent>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_CONNECT_TIMEOUT,
        WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, WINHTTP_OPTION_RECEIVE_TIMEOUT, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    };
    use windows::core::{PCWSTR, w};

    let (secure, host, port, path) = parse_http_endpoint(endpoint)?;
    let body =
        serde_json::to_vec(request).map_err(|error| format!("OpenAI speech request encoding failed: {error}"))?;
    let session = WinHttpHandle(unsafe {
        WinHttpOpen(
            w!("Freefall/0.1"),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err("OpenAI speech network session failed".into());
    }
    for (option, timeout) in [
        (WINHTTP_OPTION_CONNECT_TIMEOUT, 10_000u32),
        (WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, 30_000u32),
        (WINHTTP_OPTION_RECEIVE_TIMEOUT, 30_000u32),
    ] {
        unsafe { WinHttpSetOption(Some(session.0.cast_const()), option, Some(&timeout.to_ne_bytes())) }
            .map_err(|error| format!("OpenAI speech network timeout setup failed: {error}"))?;
    }
    let host = windows::core::HSTRING::from(host);
    let connect = WinHttpHandle(unsafe { WinHttpConnect(session.0, &host, port, 0) });
    if connect.0.is_null() {
        return Err("OpenAI speech network connection failed".into());
    }
    let path = windows::core::HSTRING::from(path);
    let flags = if secure {
        WINHTTP_FLAG_SECURE
    } else {
        windows::Win32::Networking::WinHttp::WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let request_handle = WinHttpHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            w!("POST"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    });
    if request_handle.0.is_null() {
        return Err("OpenAI speech network request could not be created".into());
    }
    if api_key.contains(['\r', '\n']) {
        return Err("OpenAI API key format is invalid".into());
    }
    let headers = format!("Content-Type: application/json\r\nAuthorization: Bearer {api_key}\r\n")
        .encode_utf16()
        .collect::<Vec<_>>();
    unsafe {
        WinHttpSendRequest(
            request_handle.0,
            Some(&headers),
            Some(body.as_ptr().cast()),
            body.len().try_into().unwrap_or(u32::MAX),
            body.len().try_into().unwrap_or(u32::MAX),
            0,
        )
        .map_err(|error| format!("OpenAI speech request failed: {error}"))?;
        WinHttpReceiveResponse(request_handle.0, std::ptr::null_mut())
            .map_err(|error| format!("OpenAI speech response failed: {error}"))?;
    }
    let mut status = 0u32;
    let mut status_size = std::mem::size_of_val(&status) as u32;
    unsafe {
        WinHttpQueryHeaders(
            request_handle.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_size,
            std::ptr::null_mut(),
        )
        .map_err(|error| format!("OpenAI speech status failed: {error}"))?;
    }
    if !(200..300).contains(&status) {
        return Err(format!("OpenAI speech request was refused with status {status}"));
    }
    let mut buffer = vec![0u8; MAX_OPENAI_RESPONSE_CHUNK];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut read = 0u32;
        unsafe {
            WinHttpReadData(
                request_handle.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            )
            .map_err(|error| format!("OpenAI speech stream failed: {error}"))?;
        }
        if read == 0 {
            return Ok(());
        }
        if sender
            .send(OpenAiEvent::Chunk(buffer[..read as usize].to_vec()))
            .is_err()
        {
            return Ok(());
        }
    }
}

fn request_openai_tts(
    endpoint: &str,
    api_key: &str,
    request: &serde_json::Value,
    sender: &SyncSender<OpenAiEvent>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        request_openai_tts_winhttp(endpoint, api_key, request, sender, cancel)
    }
    #[cfg(not(windows))]
    {
        let _ = (endpoint, api_key, request, sender, cancel);
        Err("OpenAI speech is only available on Windows".into())
    }
}

struct CloudFallbackRequest {
    text: String,
    rate: f64,
}

struct CloudReplyEngine {
    cloud: OpenAiSpeechEngine,
    local: Box<dyn SpeechEngine>,
    fallback: Option<CloudFallbackRequest>,
    using_local: bool,
}

impl CloudReplyEngine {
    fn new() -> Result<Self, String> {
        Ok(Self {
            cloud: OpenAiSpeechEngine::new()?,
            local: Box::new(WindowsSpeechEngine::new()?),
            fallback: None,
            using_local: false,
        })
    }

    fn new_with(cloud: OpenAiSpeechEngine, local: Box<dyn SpeechEngine>) -> Self {
        Self {
            cloud,
            local,
            fallback: None,
            using_local: false,
        }
    }

    fn fall_back(&mut self) -> Result<(), String> {
        let Some(request) = self.fallback.take() else {
            return Err("OpenAI speech failed before audio began".into());
        };
        self.local.speak(&request.text, request.rate, None)?;
        self.using_local = true;
        Ok(())
    }
}

impl SpeechEngine for CloudReplyEngine {
    fn speak(&mut self, text: &str, rate: f64, voice: Option<&str>) -> Result<(), String> {
        self.stop()?;
        self.fallback = Some(CloudFallbackRequest {
            text: text.to_string(),
            rate,
        });
        match self.cloud.speak(text, rate, voice) {
            Ok(()) => Ok(()),
            Err(_) => self.fall_back(),
        }
    }

    fn is_speaking(&mut self) -> Result<bool, String> {
        if self.using_local {
            return self.local.is_speaking();
        }
        match self.cloud.is_speaking() {
            Ok(true) => Ok(true),
            Ok(false) => {
                self.fallback = None;
                Ok(false)
            }
            Err(_) if !self.cloud.produced_audio => self.fall_back().map(|()| true),
            Err(error) => Err(error),
        }
    }

    fn stop(&mut self) -> Result<(), String> {
        self.fallback = None;
        self.using_local = false;
        self.cloud.stop();
        self.local.stop()
    }
}

#[cfg(windows)]
struct ComGuard;

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

#[cfg(windows)]
fn initialize_com() -> Result<ComGuard, String> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|error| format!("Windows speech initialization failed: {error}"))?;
    }
    Ok(ComGuard)
}

#[cfg(windows)]
fn windows_voice_tokens() -> Result<windows::Win32::Media::Speech::IEnumSpObjectTokens, String> {
    use windows::Win32::Media::Speech::{ISpObjectTokenCategory, SPCAT_VOICES, SpObjectTokenCategory};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::core::PCWSTR;

    let category: ISpObjectTokenCategory = unsafe { CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL) }
        .map_err(|error| format!("Windows voice catalog failed: {error}"))?;
    unsafe {
        category
            .SetId(SPCAT_VOICES, false)
            .map_err(|error| format!("Windows voice catalog id failed: {error}"))?;
        category
            .EnumTokens(PCWSTR::null(), PCWSTR::null())
            .map_err(|error| format!("Windows voice enumeration failed: {error}"))
    }
}

#[cfg(windows)]
unsafe fn take_pwstr(pointer: windows::core::PWSTR) -> String {
    let value = unsafe { pointer.to_string() }.unwrap_or_default();
    unsafe {
        windows::Win32::System::Com::CoTaskMemFree(Some(pointer.0.cast()));
    }
    value
}

#[cfg(windows)]
fn installed_windows_voices() -> Result<Vec<SpeechVoice>, String> {
    use windows::core::w;

    let _com = initialize_com()?;
    let tokens = windows_voice_tokens()?;
    let mut count = 0;
    unsafe { tokens.GetCount(&mut count) }.map_err(|error| format!("Windows voice count failed: {error}"))?;
    let mut voices = Vec::new();
    for index in 0..count.min(128) {
        let Ok(token) = (unsafe { tokens.Item(index) }) else {
            continue;
        };
        let Ok(id) = (unsafe { token.GetId() }) else {
            continue;
        };
        let id = unsafe { take_pwstr(id) };
        if id.trim().is_empty() {
            continue;
        }
        let name = unsafe { token.GetStringValue(w!("Name")) }
            .map(|pointer| unsafe { take_pwstr(pointer) })
            .unwrap_or_default();
        voices.push(SpeechVoice {
            id,
            name: if name.trim().is_empty() {
                "Windows 语音".into()
            } else {
                name
            },
        });
    }
    voices.sort_by(|left, right| left.name.to_lowercase().cmp(&right.name.to_lowercase()));
    voices.dedup_by(|left, right| left.id == right.id);
    Ok(voices)
}

#[cfg(windows)]
struct WindowsSpeechEngine {
    voice: windows::Win32::Media::Speech::ISpVoice,
    _com: ComGuard,
}

#[cfg(windows)]
unsafe impl Send for WindowsSpeechEngine {}

#[cfg(windows)]
impl WindowsSpeechEngine {
    fn new() -> Result<Self, String> {
        use windows::Win32::Media::Speech::{ISpVoice, SpVoice};
        use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

        let com = initialize_com()?;
        let voice: ISpVoice = unsafe {
            CoCreateInstance(&SpVoice, None, CLSCTX_ALL)
                .map_err(|error| format!("Windows local voice is unavailable: {error}"))?
        };
        Ok(Self { voice, _com: com })
    }

    fn rate_value(rate: f64) -> i32 {
        ((rate.clamp(0.0, 1.0) * 20.0 - 10.0).round()) as i32
    }

    fn select_voice(&self, requested: &str) -> Result<(), String> {
        let tokens = windows_voice_tokens()?;
        let mut count = 0;
        unsafe { tokens.GetCount(&mut count) }.map_err(|error| format!("Windows voice count failed: {error}"))?;
        for index in 0..count.min(128) {
            let Ok(token) = (unsafe { tokens.Item(index) }) else {
                continue;
            };
            let Ok(id) = (unsafe { token.GetId() }) else {
                continue;
            };
            let id = unsafe { take_pwstr(id) };
            if id == requested {
                return unsafe { self.voice.SetVoice(&token) }
                    .map_err(|error| format!("Windows voice selection failed: {error}"));
            }
        }
        Err("the selected Windows voice is no longer installed".into())
    }
}

#[cfg(windows)]
impl SpeechEngine for WindowsSpeechEngine {
    fn speak(&mut self, text: &str, rate: f64, voice: Option<&str>) -> Result<(), String> {
        use windows::Win32::Media::Speech::{SPF_ASYNC, SPF_PURGEBEFORESPEAK};
        use windows::core::HSTRING;

        if let Some(voice) = voice {
            self.select_voice(voice)?;
        }
        unsafe {
            self.voice
                .SetRate(Self::rate_value(rate))
                .map_err(|error| format!("Windows speech rate failed: {error}"))?;
            self.voice
                .Speak(
                    &HSTRING::from(text),
                    (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32,
                    None,
                )
                .map_err(|error| format!("Windows speech failed: {error}"))
        }
    }

    fn is_speaking(&mut self) -> Result<bool, String> {
        use windows::Win32::Media::Speech::SPRS_IS_SPEAKING;

        let mut status = windows::Win32::Media::Speech::SPVOICESTATUS::default();
        unsafe {
            self.voice
                .GetStatus(&mut status, std::ptr::null_mut())
                .map_err(|error| format!("Windows speech status failed: {error}"))?;
        }
        Ok((status.dwRunningState & SPRS_IS_SPEAKING.0 as u32) != 0)
    }

    fn stop(&mut self) -> Result<(), String> {
        use windows::Win32::Media::Speech::{SPF_ASYNC, SPF_PURGEBEFORESPEAK};
        use windows::core::PCWSTR;

        unsafe {
            self.voice
                .Speak(PCWSTR::null(), (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32, None)
                .map_err(|error| format!("Windows speech stop failed: {error}"))
        }
    }
}

fn default_pcm_sink_factory() -> PcmSinkFactory {
    #[cfg(windows)]
    {
        Arc::new(|| Ok(Box::new(WaveOutSink::new()?)))
    }
    #[cfg(not(windows))]
    {
        Arc::new(|| Err("PCM playback is only available on Windows".into()))
    }
}

#[cfg(windows)]
struct WaveBuffer {
    data: Vec<u8>,
    header: windows::Win32::Media::Audio::WAVEHDR,
}

#[cfg(windows)]
struct WaveOutSink {
    handle: windows::Win32::Media::Audio::HWAVEOUT,
    buffers: Vec<Box<WaveBuffer>>,
}

#[cfg(windows)]
unsafe impl Send for WaveOutSink {}

#[cfg(windows)]
impl WaveOutSink {
    fn new() -> Result<Self, String> {
        use windows::Win32::Media::Audio::{
            HWAVEOUT, MIDI_WAVE_OPEN_TYPE, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, waveOutOpen,
        };

        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: 24_000,
            nAvgBytesPerSec: 48_000,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut handle = HWAVEOUT::default();
        let result = unsafe {
            waveOutOpen(
                Some(&mut handle),
                WAVE_MAPPER,
                &format,
                None,
                None,
                MIDI_WAVE_OPEN_TYPE(0),
            )
        };
        if result != 0 {
            return Err(format!("Windows speech output could not open (code {result})"));
        }
        Ok(Self {
            handle,
            buffers: Vec::new(),
        })
    }

    fn cleanup(&mut self) {
        use windows::Win32::Media::Audio::WAVEHDR;
        use windows::Win32::Media::Audio::{WHDR_DONE, waveOutUnprepareHeader};

        let mut buffers = std::mem::take(&mut self.buffers);
        let mut keep = Vec::new();
        for mut buffer in buffers.drain(..) {
            if buffer.header.dwFlags & WHDR_DONE != 0 {
                unsafe {
                    waveOutUnprepareHeader(self.handle, &mut buffer.header, std::mem::size_of::<WAVEHDR>() as u32);
                }
            } else {
                keep.push(buffer);
            }
        }
        self.buffers = keep;
    }
}

#[cfg(windows)]
impl PcmSink for WaveOutSink {
    fn can_accept(&mut self) -> bool {
        self.cleanup();
        self.buffers.len() < 8
    }

    fn write(&mut self, pcm: Vec<u8>) -> Result<(), String> {
        use windows::Win32::Media::Audio::{WAVEHDR, waveOutPrepareHeader, waveOutWrite};
        use windows::core::PSTR;

        if pcm.is_empty() || pcm.len() % 2 != 0 {
            return Err("OpenAI speech returned malformed PCM".into());
        }
        let mut buffer = Box::new(WaveBuffer {
            data: pcm,
            header: WAVEHDR::default(),
        });
        buffer.header.lpData = PSTR(buffer.data.as_mut_ptr());
        buffer.header.dwBufferLength = buffer.data.len() as u32;
        let header_size = std::mem::size_of::<WAVEHDR>() as u32;
        let prepared = unsafe { waveOutPrepareHeader(self.handle, &mut buffer.header, header_size) };
        if prepared != 0 {
            return Err(format!("Windows speech output prepare failed (code {prepared})"));
        }
        let written = unsafe { waveOutWrite(self.handle, &mut buffer.header, header_size) };
        if written != 0 {
            unsafe {
                windows::Win32::Media::Audio::waveOutUnprepareHeader(self.handle, &mut buffer.header, header_size);
            }
            return Err(format!("Windows speech output write failed (code {written})"));
        }
        self.buffers.push(buffer);
        Ok(())
    }

    fn is_playing(&mut self) -> bool {
        self.cleanup();
        !self.buffers.is_empty()
    }

    fn stop(&mut self) {
        use windows::Win32::Media::Audio::{WAVEHDR, waveOutReset, waveOutUnprepareHeader};

        unsafe {
            waveOutReset(self.handle);
        }
        let buffers = std::mem::take(&mut self.buffers);
        for mut buffer in buffers {
            unsafe {
                waveOutUnprepareHeader(self.handle, &mut buffer.header, std::mem::size_of::<WAVEHDR>() as u32);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for WaveOutSink {
    fn drop(&mut self) {
        self.stop();
        unsafe {
            windows::Win32::Media::Audio::waveOutClose(self.handle);
        }
    }
}

#[cfg(not(windows))]
struct WindowsSpeechEngine;

#[cfg(not(windows))]
impl WindowsSpeechEngine {
    fn new() -> Result<Self, String> {
        Err("Windows speech is only available on Windows".into())
    }
}

#[cfg(not(windows))]
impl SpeechEngine for WindowsSpeechEngine {
    fn speak(&mut self, _text: &str, _rate: f64, _voice: Option<&str>) -> Result<(), String> {
        Err("Windows speech is only available on Windows".into())
    }

    fn is_speaking(&mut self) -> Result<bool, String> {
        Ok(false)
    }

    fn stop(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    pub(crate) struct RecordingState {
        pub spoken: Mutex<Vec<(String, i32)>>,
        pub voices: Mutex<Vec<Option<String>>>,
        pub stops: AtomicU64,
        pub created: AtomicU64,
    }

    struct RecordingEngine {
        state: Arc<RecordingState>,
        active_until_polls: u8,
        stopped: bool,
    }

    impl SpeechEngine for RecordingEngine {
        fn speak(&mut self, text: &str, rate: f64, voice: Option<&str>) -> Result<(), String> {
            self.state
                .spoken
                .lock()
                .unwrap()
                .push((text.to_string(), (rate * 100.0).round() as i32));
            self.state.voices.lock().unwrap().push(voice.map(str::to_string));
            self.active_until_polls = 8;
            self.stopped = false;
            Ok(())
        }

        fn is_speaking(&mut self) -> Result<bool, String> {
            if self.stopped || self.active_until_polls == 0 {
                return Ok(false);
            }
            self.active_until_polls -= 1;
            Ok(true)
        }

        fn stop(&mut self) -> Result<(), String> {
            self.stopped = true;
            self.state.stops.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    pub(crate) fn recording_factory(state: Arc<RecordingState>) -> SpeechFactory {
        Arc::new(move |_| {
            state.created.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(RecordingEngine {
                state: state.clone(),
                active_until_polls: 0,
                stopped: false,
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{RecordingState, recording_factory};
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicU64;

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

    #[derive(Default)]
    struct FakePcmState {
        opens: AtomicU64,
        stops: AtomicU64,
        writes: Mutex<Vec<Vec<u8>>>,
    }

    struct FakePcmSink {
        state: Arc<FakePcmState>,
        finish_after_write: bool,
        active_until_polls: u8,
    }

    impl PcmSink for FakePcmSink {
        fn can_accept(&mut self) -> bool {
            true
        }

        fn write(&mut self, pcm: Vec<u8>) -> Result<(), String> {
            self.state.writes.lock().unwrap().push(pcm);
            self.active_until_polls = if self.finish_after_write { 0 } else { 8 };
            Ok(())
        }

        fn is_playing(&mut self) -> bool {
            if self.active_until_polls == 0 {
                return false;
            }
            self.active_until_polls -= 1;
            true
        }

        fn stop(&mut self) {
            self.active_until_polls = 0;
            self.state.stops.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn fake_pcm_factory(state: Arc<FakePcmState>, finish_after_write: bool) -> PcmSinkFactory {
        Arc::new(move || {
            state.opens.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakePcmSink {
                state: state.clone(),
                finish_after_write,
                active_until_polls: 0,
            }))
        })
    }

    #[derive(Default)]
    struct FakeLocalState {
        spoken: Mutex<Vec<String>>,
        stops: AtomicU64,
    }

    struct FakeLocalEngine {
        state: Arc<FakeLocalState>,
        active_until_polls: u8,
    }

    impl SpeechEngine for FakeLocalEngine {
        fn speak(&mut self, text: &str, _rate: f64, _voice: Option<&str>) -> Result<(), String> {
            self.state.spoken.lock().unwrap().push(text.to_string());
            self.active_until_polls = 8;
            Ok(())
        }

        fn is_speaking(&mut self) -> Result<bool, String> {
            if self.active_until_polls == 0 {
                return Ok(false);
            }
            self.active_until_polls -= 1;
            Ok(true)
        }

        fn stop(&mut self) -> Result<(), String> {
            self.active_until_polls = 0;
            self.state.stops.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn fake_local(state: Arc<FakeLocalState>) -> Box<dyn SpeechEngine> {
        Box::new(FakeLocalEngine {
            state,
            active_until_polls: 0,
        })
    }

    fn fake_http_service(status: &'static str, body: Vec<u8>) -> (String, Arc<Mutex<String>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1/audio/speech", listener.local_addr().unwrap());
        let captured = Arc::new(Mutex::new(String::new()));
        let thread_captured = captured.clone();
        let join = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            let header_end = loop {
                let read = stream.read(&mut buffer).unwrap();
                assert!(read > 0, "request ended before its headers");
                request.extend_from_slice(&buffer[..read]);
                if let Some(offset) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                    break offset + 4;
                }
            };
            let header = String::from_utf8_lossy(&request[..header_end]).to_string();
            let content_length = header
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            while request.len() < header_end + content_length {
                let read = stream.read(&mut buffer).unwrap();
                assert!(read > 0, "request ended before its body");
                request.extend_from_slice(&buffer[..read]);
            }
            *thread_captured.lock().unwrap() = String::from_utf8_lossy(&request).to_string();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: audio/pcm\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
            stream.flush().unwrap();
        });
        (endpoint, captured, join)
    }

    #[test]
    fn default_is_disabled_and_bounded_text_is_prepared() {
        let settings = SpeechSettings::default();
        assert!(!settings.enabled);
        assert_eq!(settings.engine, SpeechEngineKind::System);
        assert_eq!(speech_text(" \r\n "), None);
        let long = "字".repeat(MAX_TEXT_CHARS + 10);
        let bounded = speech_text(&long).unwrap();
        assert_eq!(bounded.chars().count(), MAX_TEXT_CHARS + 1);
        assert!(bounded.ends_with('…'));
    }

    #[test]
    fn speech_is_sequential_and_stop_invalidates_pending_jobs() {
        let state = Arc::new(RecordingState::default());
        let speech = SpeechOutput::start(recording_factory(state.clone()), |_| {}).unwrap();
        speech.say(SpeechEngineKind::System, "first", 0.5, None).unwrap();
        speech.say(SpeechEngineKind::System, "second", 0.75, None).unwrap();
        eventually(|| state.spoken.lock().unwrap().len() == 2);
        assert_eq!(
            *state.spoken.lock().unwrap(),
            vec![("first".into(), 50), ("second".into(), 75)]
        );

        speech.say(SpeechEngineKind::System, "third", 0.5, None).unwrap();
        speech.stop();
        speech.say(SpeechEngineKind::System, "fourth", 0.5, None).unwrap();
        eventually(|| state.spoken.lock().unwrap().len() == 3);
        thread::sleep(Duration::from_millis(50));
        let spoken = state.spoken.lock().unwrap();
        assert_eq!(spoken.last().unwrap().0, "fourth");
        assert!(!spoken.iter().any(|(text, _)| text == "third"));
    }

    #[test]
    fn engine_is_created_lazily_and_settings_round_trip() {
        let state = Arc::new(RecordingState::default());
        let speech = SpeechOutput::start(recording_factory(state.clone()), |_| {}).unwrap();
        thread::sleep(Duration::from_millis(20));
        assert_eq!(state.created.load(Ordering::SeqCst), 0);
        speech.say(SpeechEngineKind::System, "hello", 0.5, None).unwrap();
        eventually(|| state.created.load(Ordering::SeqCst) == 1);

        let directory = std::env::temp_dir().join(format!(
            "freefall-speech-settings-{}-{}",
            std::process::id(),
            AtomicU64::new(0).fetch_add(1, Ordering::SeqCst)
        ));
        let path = directory.join("settings.json");
        let settings = SpeechSettings {
            enabled: true,
            engine: SpeechEngineKind::System,
            voice: Some("voice-id".into()),
            rate: 0.8,
        };
        update_settings(&path, &settings).unwrap();
        assert_eq!(load_settings(&path), settings);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn selected_voice_is_forwarded_to_the_engine() {
        let state = Arc::new(RecordingState::default());
        let speech = SpeechOutput::start(recording_factory(state.clone()), |_| {}).unwrap();
        speech
            .say(SpeechEngineKind::System, "hello", 0.5, Some("voice-id"))
            .unwrap();
        eventually(|| !state.voices.lock().unwrap().is_empty());
        assert_eq!(*state.voices.lock().unwrap(), vec![Some("voice-id".to_string())]);
    }

    #[test]
    fn cloud_reply_falls_back_locally_when_the_api_key_is_unavailable() {
        let local = Arc::new(FakeLocalState::default());
        let pcm = Arc::new(FakePcmState::default());
        let cloud = OpenAiSpeechEngine::new_with(
            "http://127.0.0.1:1/v1/audio/speech".into(),
            fake_pcm_factory(pcm.clone(), true),
            None,
            false,
        );
        let mut reply = CloudReplyEngine::new_with(cloud, fake_local(local.clone()));

        reply.speak("local fallback", 0.5, None).unwrap();

        assert!(reply.is_speaking().unwrap());
        assert_eq!(*local.spoken.lock().unwrap(), vec!["local fallback".to_string()]);
        assert_eq!(pcm.opens.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn cloud_reply_falls_back_locally_when_the_first_audio_block_fails() {
        let (endpoint, _, join) = fake_http_service("503 Service Unavailable", Vec::new());
        let local = Arc::new(FakeLocalState::default());
        let pcm = Arc::new(FakePcmState::default());
        let cloud = OpenAiSpeechEngine::new_with(
            endpoint,
            fake_pcm_factory(pcm.clone(), true),
            Some("test-key-not-a-real-secret".into()),
            false,
        );
        let mut reply = CloudReplyEngine::new_with(cloud, fake_local(local.clone()));

        reply.speak("fallback after refusal", 0.5, Some("coral")).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while local.spoken.lock().unwrap().is_empty() {
            assert!(reply.is_speaking().unwrap());
            assert!(std::time::Instant::now() < deadline, "local fallback did not start");
            thread::sleep(Duration::from_millis(5));
        }
        join.join().unwrap();

        assert_eq!(
            *local.spoken.lock().unwrap(),
            vec!["fallback after refusal".to_string()]
        );
        assert_eq!(pcm.opens.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn openai_stream_sends_a_bounded_request_and_plays_pcm_in_order() {
        let pcm_bytes = vec![1, 0, 2, 0, 3, 0];
        let (endpoint, captured, join) = fake_http_service("200 OK", pcm_bytes.clone());
        let pcm = Arc::new(FakePcmState::default());
        let mut engine = OpenAiSpeechEngine::new_with(
            endpoint,
            fake_pcm_factory(pcm.clone(), true),
            Some("test-key-not-a-real-secret".into()),
            false,
        );

        engine.speak("stream this reply", 0.75, Some("coral")).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let speaking = engine.is_speaking().unwrap();
            let written = pcm.writes.lock().unwrap().iter().map(Vec::len).sum::<usize>();
            if !speaking && written == pcm_bytes.len() {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "streamed PCM did not finish");
            thread::sleep(Duration::from_millis(5));
        }
        join.join().unwrap();

        let played = pcm.writes.lock().unwrap().concat();
        assert_eq!(played, pcm_bytes);
        let request = captured.lock().unwrap();
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /v1/audio/speech HTTP/1.1"));
        assert!(headers.contains("\r\nAuthorization: Bearer test-key-not-a-real-secret\r\n"));
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["model"], OPENAI_TTS_MODEL);
        assert_eq!(body["input"], "stream this reply");
        assert_eq!(body["voice"], "coral");
        assert_eq!(body["response_format"], "pcm");
        assert_eq!(body["speed"], 1.25);
    }

    #[test]
    fn cloud_failure_after_playback_begins_does_not_restart_locally() {
        let local = Arc::new(FakeLocalState::default());
        let pcm = Arc::new(FakePcmState::default());
        let mut cloud = OpenAiSpeechEngine::new_with(
            "http://127.0.0.1:1/v1/audio/speech".into(),
            fake_pcm_factory(pcm.clone(), false),
            Some("test-key-not-a-real-secret".into()),
            false,
        );
        let (sender, receiver) = mpsc::sync_channel(8);
        sender.send(OpenAiEvent::Chunk(vec![0, 0])).unwrap();
        sender.send(OpenAiEvent::Error("stream interrupted".into())).unwrap();
        cloud.receiver = Some(receiver);
        cloud.cancel = Some(Arc::new(AtomicBool::new(false)));
        let mut reply = CloudReplyEngine::new_with(cloud, fake_local(local.clone()));
        reply.fallback = Some(CloudFallbackRequest {
            text: "must not replay".into(),
            rate: 0.5,
        });

        assert!(reply.is_speaking().unwrap());
        let error = reply.is_speaking().unwrap_err();

        assert!(error.contains("after playback began"));
        assert!(local.spoken.lock().unwrap().is_empty());
        assert_eq!(pcm.opens.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn stopping_cloud_speech_cancels_network_and_discards_pending_audio() {
        let pcm = Arc::new(FakePcmState::default());
        let mut cloud = OpenAiSpeechEngine::new_with(
            "http://127.0.0.1:1/v1/audio/speech".into(),
            fake_pcm_factory(pcm.clone(), false),
            Some("test-key-not-a-real-secret".into()),
            false,
        );
        let (_sender, receiver) = mpsc::sync_channel(8);
        let cancel = Arc::new(AtomicBool::new(false));
        cloud.receiver = Some(receiver);
        cloud.cancel = Some(cancel.clone());
        cloud.deferred = Some(vec![7, 0]);
        assert!(cloud.is_speaking().unwrap());

        cloud.stop();

        assert!(cancel.load(Ordering::SeqCst));
        assert!(cloud.receiver.is_none());
        assert!(cloud.deferred.is_none());
        assert!(cloud.sink.is_none());
        assert!(cloud.leftover.is_empty());
        assert!(pcm.stops.load(Ordering::SeqCst) >= 1);
    }

    #[test]
    fn openai_rejects_a_trailing_partial_pcm_sample() {
        let pcm = Arc::new(FakePcmState::default());
        let mut cloud = OpenAiSpeechEngine::new_with(
            "http://127.0.0.1:1/v1/audio/speech".into(),
            fake_pcm_factory(pcm, true),
            Some("test-key-not-a-real-secret".into()),
            false,
        );
        let (sender, receiver) = mpsc::sync_channel(8);
        sender.send(OpenAiEvent::Chunk(vec![0, 0, 1])).unwrap();
        sender.send(OpenAiEvent::Complete).unwrap();
        cloud.receiver = Some(receiver);
        cloud.cancel = Some(Arc::new(AtomicBool::new(false)));

        assert!(cloud.is_speaking().unwrap());
        assert!(cloud.is_speaking().unwrap_err().contains("malformed PCM"));
    }

    #[derive(Default)]
    struct SwitchState {
        created: Mutex<Vec<SpeechEngineKind>>,
        spoken: Mutex<Vec<String>>,
        stops: AtomicU64,
    }

    struct SwitchEngine {
        kind: SpeechEngineKind,
        state: Arc<SwitchState>,
        active_until_polls: u8,
    }

    impl SpeechEngine for SwitchEngine {
        fn speak(&mut self, text: &str, _rate: f64, _voice: Option<&str>) -> Result<(), String> {
            self.state
                .spoken
                .lock()
                .unwrap()
                .push(format!("{:?}:{text}", self.kind));
            self.active_until_polls = 2;
            Ok(())
        }

        fn is_speaking(&mut self) -> Result<bool, String> {
            if self.active_until_polls == 0 {
                return Ok(false);
            }
            self.active_until_polls -= 1;
            Ok(true)
        }

        fn stop(&mut self) -> Result<(), String> {
            self.active_until_polls = 0;
            self.state.stops.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn switching_reply_engines_stops_the_previous_engine_before_replacing_it() {
        let state = Arc::new(SwitchState::default());
        let factory_state = state.clone();
        let factory: SpeechFactory = Arc::new(move |kind| {
            factory_state.created.lock().unwrap().push(kind);
            Ok(Box::new(SwitchEngine {
                kind,
                state: factory_state.clone(),
                active_until_polls: 0,
            }))
        });
        let speech = SpeechOutput::start(factory, |_| {}).unwrap();
        speech.say(SpeechEngineKind::System, "one", 0.5, None).unwrap();
        speech.say(SpeechEngineKind::Openai, "two", 0.5, None).unwrap();
        speech.say(SpeechEngineKind::System, "three", 0.5, None).unwrap();

        eventually(|| state.spoken.lock().unwrap().len() == 3);

        assert_eq!(
            *state.created.lock().unwrap(),
            vec![
                SpeechEngineKind::System,
                SpeechEngineKind::Openai,
                SpeechEngineKind::System
            ]
        );
        assert!(state.stops.load(Ordering::SeqCst) >= 2);
        speech.shutdown();
    }

    #[cfg(windows)]
    #[test]
    fn real_windows_voice_initializes_and_reports_idle_without_speaking() {
        let mut engine = WindowsSpeechEngine::new().unwrap();
        assert!(!engine.is_speaking().unwrap());
        let voices = installed_voices();
        assert!(!voices.is_empty());
        assert!(
            voices
                .iter()
                .all(|voice| !voice.id.trim().is_empty() && !voice.name.trim().is_empty())
        );
        engine.select_voice(&voices[0].id).unwrap();
        assert!(engine.select_voice("missing-freefall-voice").is_err());
    }
}
