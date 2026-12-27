//! Continuous shared-mode WASAPI capture and render. COM objects are created,
//! used and released only on the dedicated audio thread.

pub mod microphone;

use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, RPC_E_CHANGED_MODE};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMOPTIONS_NONE, AUDIO_EFFECT,
    AUDIO_EFFECT_STATE, AUDIO_EFFECT_STATE_ON, AudioCategory_Communications, AudioClientProperties,
    DEVICE_STATE_ACTIVE, EDataFlow, ERole, IAcousticEchoCancellationControl, IAudioCaptureClient, IAudioClient,
    IAudioClient2, IAudioEffectsManager, IAudioRenderClient, IMMDevice, IMMDeviceCollection, IMMDeviceEnumerator,
    MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture, eCommunications, eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, STGM_READ,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects};
use windows::core::{GUID, HSTRING, Interface, PCWSTR};

use crate::audio::{AudioDiagnostic, DuplexAudio};
use crate::live::{BoundedFifo, CHUNK_20MS_BYTES, Encoding, Pcm16Converter, SourceFormat, TARGET_RATE};
use microphone::{
    AudioInputDevice, MicrophoneSelectionStatus, MicrophoneSettings, MicrophoneSnapshot, ResolvedMicrophone,
};

const BUFFER_DURATION_100NS: i64 = 10_000_000;
const WAIT_MS: u32 = 10;
const MAX_RENDER_PACKETS: usize = 64;
const MAX_INPUT_CHUNKS: usize = 32;
const MAX_NOTICES: usize = 32;
const AUDIO_EFFECT_TYPE_ACOUSTIC_ECHO_CANCELLATION: GUID = GUID::from_values(
    0x6f64adbe,
    0x8211,
    0x11e2,
    [0x8c, 0x70, 0x2c, 0x27, 0xd7, 0xf0, 0x01, 0xfa],
);

#[derive(Debug, Clone)]
pub struct AudioNotice {
    pub kind: String,
    pub detail: String,
}

/// Active capture route, exposed to callers that need the fallback state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrophoneRoute {
    pub requested_id: Option<String>,
    pub active_id: String,
    pub status: MicrophoneSelectionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioEndpointReadiness {
    pub input_count: usize,
    pub output_count: usize,
    pub has_default_input: bool,
    pub has_default_output: bool,
    pub selected_input_available: bool,
    pub selected_input_missing: bool,
}

struct Shared {
    input: Mutex<BoundedFifo<Vec<u8>>>,
    notices: Mutex<BoundedFifo<AudioNotice>>,
    generation: AtomicU64,
    stopping: AtomicBool,
    microphone: Mutex<Option<MicrophoneRoute>>,
}

enum RenderCommand {
    Play { generation: u64, pcm: Vec<u8> },
    SelectMicrophone { preference: Option<String> },
}

/// Handle to a live WASAPI worker. Calls are non-blocking: PCM enters a
/// bounded pipe and an interrupt advances the shared generation before the
/// audio thread is scheduled.
pub struct WasapiDuplex {
    shared: Arc<Shared>,
    commands: SyncSender<RenderCommand>,
    join: Option<thread::JoinHandle<()>>,
}

impl DuplexAudio for WasapiDuplex {
    fn next_input(&self) -> Option<Vec<u8>> {
        WasapiDuplex::next_input(self)
    }

    fn play(&self, generation: u64, pcm: Vec<u8>) -> Result<(), String> {
        WasapiDuplex::play(self, generation, pcm)
    }

    fn interrupt(&self, generation: u64) {
        WasapiDuplex::interrupt(self, generation);
    }

    fn select_microphone(&self, device_id: Option<&str>) -> Result<(), String> {
        WasapiDuplex::select_microphone(self, device_id)
    }

    fn stop(&mut self) {
        WasapiDuplex::stop(self);
    }

    fn next_diagnostic(&self) -> Option<AudioDiagnostic> {
        self.next_notice().map(|notice| AudioDiagnostic {
            kind: notice.kind,
            detail: notice.detail,
        })
    }
}

impl WasapiDuplex {
    /// Start capture with the saved microphone choice (system default if absent).
    pub fn start() -> Result<Self, String> {
        let selected = microphone::load_selection(&microphone::default_path());
        Self::start_with_selection(selected)
    }

    /// Start capture with an explicit choice, without reading the settings file.
    pub fn start_with_selection(selected_id: Option<String>) -> Result<Self, String> {
        let selected_id = microphone::normalize_selection(selected_id.as_deref());
        let shared = Arc::new(Shared {
            input: Mutex::new(BoundedFifo::new(MAX_INPUT_CHUNKS)),
            notices: Mutex::new(BoundedFifo::new(MAX_NOTICES)),
            generation: AtomicU64::new(1),
            stopping: AtomicBool::new(false),
            microphone: Mutex::new(None),
        });
        let (commands, receiver) = mpsc::sync_channel(MAX_RENDER_PACKETS);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker_shared = shared.clone();
        let worker_selection = selected_id.clone();
        let join = thread::Builder::new()
            .name("freefall-wasapi".into())
            .spawn(move || audio_thread(worker_shared, receiver, ready_tx, worker_selection))
            .map_err(|error| error.to_string())?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                shared,
                commands,
                join: Some(join),
            }),
            Ok(Err(error)) => {
                let _ = join.join();
                Err(error)
            }
            Err(_) => {
                shared.stopping.store(true, Ordering::SeqCst);
                Err("audio worker did not start".into())
            }
        }
    }

    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::SeqCst)
    }

    /// The capture endpoint currently in use and whether the choice fell back.
    pub fn microphone_route(&self) -> Option<MicrophoneRoute> {
        self.shared.microphone.lock().ok()?.clone()
    }

    /// Audio thread writes fixed 20 ms chunks into this bounded queue.
    pub fn next_input(&self) -> Option<Vec<u8>> {
        self.shared.input.lock().ok()?.pop()
    }

    pub fn next_notice(&self) -> Option<AudioNotice> {
        self.shared.notices.lock().ok()?.pop()
    }

    pub fn play(&self, generation: u64, pcm: Vec<u8>) -> Result<(), String> {
        if generation != self.generation() {
            return Err("stale playback generation".into());
        }
        self.commands
            .try_send(RenderCommand::Play { generation, pcm })
            .map_err(|_| "audio render queue is full".to_string())
    }

    /// Reopen only the capture endpoint on the audio worker. Playback and stop
    /// generations remain owned by the same worker and continue to apply.
    pub fn select_microphone(&self, device_id: Option<&str>) -> Result<(), String> {
        self.commands
            .try_send(RenderCommand::SelectMicrophone {
                preference: microphone::normalize_selection(device_id),
            })
            .map_err(|_| "audio control queue is full".to_string())
    }

    /// This is local and immediate. Even if the worker is blocked in WASAPI,
    /// it sees the new generation before writing its next render packet.
    pub fn interrupt(&self, new_generation: u64) {
        let mut current = self.shared.generation.load(Ordering::SeqCst);
        while new_generation > current {
            match self
                .shared
                .generation
                .compare_exchange(current, new_generation, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
    }

    pub fn stop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for WasapiDuplex {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Event(HANDLE);

impl Event {
    fn create() -> Result<Self, String> {
        // SAFETY: no name or attributes; ownership is held by this wrapper.
        unsafe { CreateEventW(None, false, false, None) }
            .map(Self)
            .map_err(|error| error.to_string())
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle was created by CreateEventW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct ActiveEndpoint {
    client: IAudioClient,
    event: Event,
    buffer_frames: u32,
    format: SourceFormat,
    device_id: String,
}

struct ComApartment {
    owned: bool,
}

impl ComApartment {
    fn initialize() -> Result<Self, String> {
        // SAFETY: the caller thread initializes COM for its own use.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.is_ok() {
            Ok(Self { owned: true })
        } else if result == RPC_E_CHANGED_MODE {
            Ok(Self { owned: false })
        } else {
            Err(format!("audio COM initialization failed: {result:?}"))
        }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: balances this guard's successful CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    }
}

struct CaptureState {
    renderer: RenderBuffer,
    converter: Pcm16Converter,
    pending: Vec<u8>,
    generation: u64,
}

fn audio_thread(
    shared: Arc<Shared>,
    commands: Receiver<RenderCommand>,
    ready: SyncSender<Result<(), String>>,
    mut preference: Option<String>,
) {
    let _com = match ComApartment::initialize() {
        Ok(com) => com,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let mut initial = match open_endpoints(preference.as_deref()) {
        Ok(endpoints) => endpoints,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    publish_microphone_route(
        &shared,
        preference.as_deref(),
        &initial.capture.device_id,
        &initial.microphone,
    );
    announce_microphone(&shared, &ResolvedMicrophone::system_default(), &initial.microphone);
    let _ = ready.send(Ok(()));

    let mut capturing = unsafe { initial.capture.client.Start().is_ok() };
    let mut rendering = unsafe { initial.render.client.Start().is_ok() };
    let mut state = CaptureState {
        renderer: RenderBuffer::default(),
        converter: capture_converter(initial.capture.format),
        pending: Vec::new(),
        generation: shared.generation.load(Ordering::SeqCst),
    };
    if !capturing || !rendering {
        notice(&shared, "audio_start_failed", "a shared-mode endpoint did not start");
    }
    let mut checked_defaults = Instant::now();
    let mut last_reconnect = Instant::now();

    while !shared.stopping.load(Ordering::SeqCst) {
        loop {
            match commands.try_recv() {
                Ok(RenderCommand::Play { generation, pcm })
                    if generation == state.generation && capturing && rendering =>
                {
                    state.renderer.push_pcm16(&pcm, initial.render.format);
                }
                Ok(RenderCommand::Play { .. }) => {}
                Ok(RenderCommand::SelectMicrophone { preference: next }) => {
                    preference = next;
                    if let Err(error) = adopt_reopened(
                        &shared,
                        preference.as_deref(),
                        &mut initial,
                        &mut capturing,
                        &mut rendering,
                        &mut state,
                    ) {
                        notice(&shared, "microphone_reopen_failed", &error);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    shared.stopping.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
        let observed_generation = shared.generation.load(Ordering::SeqCst);
        if observed_generation != state.generation {
            state.generation = observed_generation;
            state.renderer.clear();
            // A hard local interrupt also flushes frames already in WASAPI.
            if rendering {
                unsafe {
                    let _ = initial.render.client.Stop();
                    let _ = initial.render.client.Reset();
                    rendering = initial.render.client.Start().is_ok();
                }
            }
        }

        // SAFETY: both event handles belong to active streams on this thread.
        let _ = unsafe { WaitForMultipleObjects(&[initial.capture.event.0, initial.render.event.0], false, WAIT_MS) };
        if capturing
            && let Err(error) = drain_capture(&shared, &mut initial.capture, &mut state.converter, &mut state.pending)
        {
            notice(&shared, "capture_recovering", &error);
            flush_audio(&shared, &mut state.renderer);
            last_reconnect = Instant::now();
            match adopt_reopened(
                &shared,
                preference.as_deref(),
                &mut initial,
                &mut capturing,
                &mut rendering,
                &mut state,
            ) {
                Ok(detail) => notice(&shared, "audio_recovered", &detail),
                Err(_) => notice(&shared, "audio_silent", "capture and render remain stopped"),
            }
        }
        if rendering && let Err(error) = fill_render(&mut initial.render, &mut state.renderer) {
            notice(&shared, "render_recovering", &error);
            flush_audio(&shared, &mut state.renderer);
            last_reconnect = Instant::now();
            match adopt_reopened(
                &shared,
                preference.as_deref(),
                &mut initial,
                &mut capturing,
                &mut rendering,
                &mut state,
            ) {
                Ok(detail) => notice(&shared, "audio_recovered", &detail),
                Err(_) => notice(&shared, "audio_silent", "capture and render remain stopped"),
            }
        }

        if (!capturing || !rendering) && last_reconnect.elapsed() >= Duration::from_secs(1) {
            last_reconnect = Instant::now();
            match adopt_reopened(
                &shared,
                preference.as_deref(),
                &mut initial,
                &mut capturing,
                &mut rendering,
                &mut state,
            ) {
                Ok(detail) => notice(&shared, "audio_recovered", &detail),
                Err(error) => notice(&shared, "audio_retry_failed", &error),
            }
        }

        if checked_defaults.elapsed() >= Duration::from_millis(500) {
            checked_defaults = Instant::now();
            match capture_target(preference.as_deref()) {
                Ok((capture, resolved, render)) => {
                    let changed = capture != initial.capture.device_id
                        || render != initial.render.device_id
                        || resolved.status != initial.microphone.status;
                    if changed {
                        if resolved.status == initial.microphone.status {
                            notice(&shared, "default_device_changed", "reopening the new default endpoints");
                        }
                        match adopt_reopened(
                            &shared,
                            preference.as_deref(),
                            &mut initial,
                            &mut capturing,
                            &mut rendering,
                            &mut state,
                        ) {
                            Ok(detail) => notice(&shared, "audio_recovered", &detail),
                            Err(error) => notice(&shared, "audio_retry_failed", &error),
                        }
                    }
                }
                Err(error) => notice(&shared, "device_query_failed", &error),
            }
        }
    }
    if capturing {
        unsafe {
            let _ = initial.capture.client.Stop();
            let _ = initial.capture.client.Reset();
        }
    }
    if rendering {
        unsafe {
            let _ = initial.render.client.Stop();
            let _ = initial.render.client.Reset();
        }
    }
    drop(initial);
}

fn notice(shared: &Shared, kind: &str, detail: &str) {
    if let Ok(mut notices) = shared.notices.lock() {
        notices.push_drop_oldest(AudioNotice {
            kind: kind.into(),
            detail: detail.chars().take(240).collect(),
        });
    }
}

fn flush_audio(shared: &Shared, renderer: &mut RenderBuffer) {
    renderer.clear();
    if let Ok(mut input) = shared.input.lock() {
        input.clear();
    }
}

struct Endpoints {
    capture: ActiveEndpoint,
    render: ActiveEndpoint,
    microphone: ResolvedMicrophone,
}

fn capture_converter(format: SourceFormat) -> Pcm16Converter {
    Pcm16Converter::new(format).unwrap_or_else(|_| {
        Pcm16Converter::new(SourceFormat {
            rate: 24_000,
            channels: 1,
            encoding: Encoding::I16,
        })
        .expect("fixed audio format")
    })
}

fn adopt_reopened(
    shared: &Shared,
    preference: Option<&str>,
    active: &mut Endpoints,
    capturing: &mut bool,
    rendering: &mut bool,
    state: &mut CaptureState,
) -> Result<String, String> {
    let previous = active.microphone.clone();
    let detail = reopen_and_replace(active, capturing, rendering, preference)?;
    state.renderer = RenderBuffer::default();
    state.converter = capture_converter(active.capture.format);
    state.pending.clear();
    state.generation = shared.generation.load(Ordering::SeqCst);
    publish_microphone_route(shared, preference, &active.capture.device_id, &active.microphone);
    announce_microphone(shared, &previous, &active.microphone);
    Ok(detail)
}

fn publish_microphone_route(shared: &Shared, preference: Option<&str>, active_id: &str, resolved: &ResolvedMicrophone) {
    if let Ok(mut route) = shared.microphone.lock() {
        *route = Some(MicrophoneRoute {
            requested_id: preference.map(str::to_string),
            active_id: active_id.to_string(),
            status: resolved.status.clone(),
        });
    }
}

fn announce_microphone(shared: &Shared, previous: &ResolvedMicrophone, current: &ResolvedMicrophone) {
    if previous == current {
        return;
    }
    match &current.status {
        MicrophoneSelectionStatus::SystemDefault => {}
        MicrophoneSelectionStatus::Selected { id, name } => {
            let kind = if matches!(previous.status, MicrophoneSelectionStatus::FallbackToDefault { .. }) {
                "microphone_restored"
            } else {
                "microphone_selected"
            };
            notice(shared, kind, &format!("{name} ({id})"));
        }
        MicrophoneSelectionStatus::FallbackToDefault { requested_id } => {
            notice(
                shared,
                "microphone_fallback",
                &format!("selected microphone {requested_id} is not connected; using the system default"),
            );
        }
    }
}

/// Enumerate active WASAPI capture endpoints with stable ids and default flag.
pub fn list_input_devices() -> Result<Vec<AudioInputDevice>, String> {
    let _com = ComApartment::initialize()?;
    let enumerator = device_enumerator()?;
    active_input_devices(&enumerator)
}

/// Full device list, saved selection and effective route for a settings surface.
pub fn microphone_snapshot(settings: &MicrophoneSettings) -> Result<MicrophoneSnapshot, String> {
    let devices = list_input_devices()?;
    Ok(settings.snapshot(&devices))
}

/// Same snapshot using the persisted default settings path.
pub fn current_microphone_snapshot() -> Result<MicrophoneSnapshot, String> {
    let settings = MicrophoneSettings::load(MicrophoneSettings::default_path());
    microphone_snapshot(&settings)
}

/// Side-effect-free endpoint inventory used by System Status. It enumerates
/// active endpoints but does not open audio clients or start a stream.
pub fn endpoint_readiness(settings: &MicrophoneSettings) -> Result<AudioEndpointReadiness, String> {
    let _com = ComApartment::initialize()?;
    let enumerator = device_enumerator()?;
    let inputs = active_input_devices(&enumerator)?;
    let outputs = active_endpoint_count(&enumerator, eRender)?;
    let snapshot = settings.snapshot(&inputs);
    Ok(AudioEndpointReadiness {
        input_count: inputs.len(),
        output_count: outputs,
        has_default_input: inputs.iter().any(|device| device.is_default),
        has_default_output: unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.is_ok(),
        selected_input_available: matches!(snapshot.status, MicrophoneSelectionStatus::Selected { .. }),
        selected_input_missing: matches!(snapshot.status, MicrophoneSelectionStatus::FallbackToDefault { .. }),
    })
}

fn open_endpoints(preference: Option<&str>) -> Result<Endpoints, String> {
    let (capture, microphone, render) = open_pair(preference)?;
    Ok(Endpoints {
        capture: ActiveEndpoint {
            client: capture.client,
            event: capture.event,
            buffer_frames: capture.buffer_frames,
            format: capture.format,
            device_id: capture.device_id,
        },
        render: ActiveEndpoint {
            client: render.client,
            event: render.event,
            buffer_frames: render.buffer_frames,
            format: render.format,
            device_id: render.device_id,
        },
        microphone,
    })
}

struct Opened {
    client: IAudioClient,
    event: Event,
    buffer_frames: u32,
    format: SourceFormat,
    device_id: String,
}

fn open_pair(preference: Option<&str>) -> Result<(Opened, ResolvedMicrophone, Opened), String> {
    let (capture, microphone) = open_capture(preference)?;
    let render = open_render()?;
    configure_echo_cancellation(&capture.client, &render.device_id);
    Ok((capture, microphone, render))
}

fn configure_echo_cancellation(client: &IAudioClient, render_endpoint_id: &str) {
    let Ok(control) = (unsafe { client.GetService::<IAcousticEchoCancellationControl>() }) else {
        return;
    };
    let endpoint: Vec<u16> = render_endpoint_id.encode_utf16().chain(std::iter::once(0)).collect();
    let _ = unsafe { control.SetEchoCancellationRenderEndpoint(PCWSTR::from_raw(endpoint.as_ptr())) };
}

fn echo_cancellation_state(client: &IAudioClient) -> Option<AUDIO_EFFECT_STATE> {
    let manager = unsafe { client.GetService::<IAudioEffectsManager>() }.ok()?;
    let mut effects: *mut AUDIO_EFFECT = ptr::null_mut();
    let mut count = 0u32;
    if unsafe { manager.GetAudioEffects(&mut effects, &mut count) }.is_err() {
        return None;
    }
    let state = if effects.is_null() || count == 0 {
        None
    } else {
        let items = unsafe { std::slice::from_raw_parts(effects, count as usize) };
        items
            .iter()
            .find(|effect| effect.id == AUDIO_EFFECT_TYPE_ACOUSTIC_ECHO_CANCELLATION)
            .map(|effect| effect.state)
    };
    if !effects.is_null() {
        unsafe { CoTaskMemFree(Some(effects.cast())) };
    }
    state
}

fn open_capture(preference: Option<&str>) -> Result<(Opened, ResolvedMicrophone), String> {
    let enumerator = device_enumerator()?;
    let devices = active_input_devices(&enumerator)?;
    let resolved = microphone::resolve(preference, &devices);
    if let Some(id) = resolved.target_id.clone() {
        let opened = unsafe { enumerator.GetDevice(&HSTRING::from(id.as_str())) }
            .map_err(|error| error.to_string())
            .and_then(|device| open_endpoint_device(&device, true));
        if let Ok(opened) = opened {
            return Ok((opened, resolved));
        }
        // The endpoint vanished between enumeration and open: use the default.
        let fallback = default_device_for(&enumerator, eCapture, eCommunications)?;
        let opened = open_endpoint_device(&fallback, true)?;
        let status = MicrophoneSelectionStatus::FallbackToDefault { requested_id: id };
        return Ok((
            opened,
            ResolvedMicrophone {
                target_id: None,
                status,
            },
        ));
    }
    let device = default_device_for(&enumerator, eCapture, eCommunications)?;
    let opened = open_endpoint_device(&device, true)?;
    Ok((opened, resolved))
}

fn open_render() -> Result<Opened, String> {
    let enumerator = device_enumerator()?;
    let device = default_device_for(&enumerator, eRender, eConsole)?;
    open_endpoint_device(&device, false)
}

fn open_endpoint_device(device: &IMMDevice, communications: bool) -> Result<Opened, String> {
    // Every call is assigned to an interface owned by this thread. No COM
    // interface crosses the thread boundary.
    let device_id = device_id(device);
    let client: IAudioClient =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|error| format!("audio activate failed: {error}"))?;
    if communications {
        let client2: IAudioClient2 = client
            .cast()
            .map_err(|error| format!("communications audio client unavailable: {error}"))?;
        let properties = AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            bIsOffload: false.into(),
            eCategory: AudioCategory_Communications,
            Options: AUDCLNT_STREAMOPTIONS_NONE,
        };
        unsafe { client2.SetClientProperties(&properties) }
            .map_err(|error| format!("communications audio category failed: {error}"))?;
    }
    let format_ptr = unsafe { client.GetMixFormat() }.map_err(|error| error.to_string())?;
    let format = match parse_format(format_ptr) {
        Ok(format) => format,
        Err(error) => {
            unsafe { CoTaskMemFree(Some(format_ptr.cast())) };
            return Err(error);
        }
    };
    let event = match Event::create() {
        Ok(event) => event,
        Err(error) => {
            unsafe { CoTaskMemFree(Some(format_ptr.cast())) };
            return Err(error);
        }
    };
    let initialize = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            BUFFER_DURATION_100NS,
            0,
            format_ptr,
            None,
        )
    };
    if initialize.is_err() {
        unsafe { CoTaskMemFree(Some(format_ptr.cast())) };
        return Err(format!("audio initialize failed: {initialize:?}"));
    }
    unsafe { client.SetEventHandle(event.0) }.map_err(|error| error.to_string())?;
    let buffer_frames = unsafe { client.GetBufferSize() }.map_err(|error| error.to_string())?;
    unsafe { CoTaskMemFree(Some(format_ptr.cast())) };
    Ok(Opened {
        client,
        event,
        buffer_frames,
        format,
        device_id,
    })
}

fn reopen_and_replace(
    active: &mut Endpoints,
    capturing: &mut bool,
    rendering: &mut bool,
    preference: Option<&str>,
) -> Result<String, String> {
    *capturing = false;
    *rendering = false;
    unsafe {
        let _ = active.capture.client.Stop();
        let _ = active.capture.client.Reset();
        let _ = active.render.client.Stop();
        let _ = active.render.client.Reset();
    }
    let (capture, microphone, render) = open_pair(preference)?;
    let detail = format!(
        "capture={} Hz {} ch; render={} Hz {} ch",
        capture.format.rate, capture.format.channels, render.format.rate, render.format.channels
    );
    active.capture = ActiveEndpoint {
        client: capture.client,
        event: capture.event,
        buffer_frames: capture.buffer_frames,
        format: capture.format,
        device_id: capture.device_id,
    };
    active.render = ActiveEndpoint {
        client: render.client,
        event: render.event,
        buffer_frames: render.buffer_frames,
        format: render.format,
        device_id: render.device_id,
    };
    active.microphone = microphone;
    *capturing = unsafe { active.capture.client.Start().is_ok() };
    *rendering = unsafe { active.render.client.Start().is_ok() };
    if !*capturing || !*rendering {
        return Err("reopened endpoint did not start".into());
    }
    Ok(detail)
}

fn device_enumerator() -> Result<IMMDeviceEnumerator, String> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|error| format!("audio enumerator failed: {error}"))
}

fn default_device_for(enumerator: &IMMDeviceEnumerator, flow: EDataFlow, role: ERole) -> Result<IMMDevice, String> {
    unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }
        .map_err(|error| format!("no default audio endpoint: {error}"))
}

fn capture_target(preference: Option<&str>) -> Result<(String, ResolvedMicrophone, String), String> {
    let enumerator = device_enumerator()?;
    let devices = active_input_devices(&enumerator)?;
    let resolved = microphone::resolve(preference, &devices);
    let desired_capture = match &resolved.target_id {
        Some(id) => id.clone(),
        None => device_id(&default_device_for(&enumerator, eCapture, eCommunications)?),
    };
    let default_render = device_id(&default_device_for(&enumerator, eRender, eConsole)?);
    Ok((desired_capture, resolved, default_render))
}

fn active_input_devices(enumerator: &IMMDeviceEnumerator) -> Result<Vec<AudioInputDevice>, String> {
    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications) }
        .ok()
        .map(|device| device_id(&device));
    let collection: IMMDeviceCollection = unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) }
        .map_err(|error| format!("audio endpoint enumeration failed: {error}"))?;
    let count = unsafe { collection.GetCount() }.map_err(|error| error.to_string())?;
    let mut devices = Vec::new();
    for index in 0..count {
        let Ok(device) = (unsafe { collection.Item(index) }) else {
            continue;
        };
        let Some(id) = endpoint_id(&device) else {
            continue;
        };
        let name = device_friendly_name(&device).unwrap_or_else(|| "Microphone".into());
        let is_default = default_id.as_deref() == Some(id.as_str());
        devices.push(AudioInputDevice { id, name, is_default });
    }
    microphone::disambiguate_names(&mut devices);
    Ok(devices)
}

fn active_endpoint_count(enumerator: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<usize, String> {
    let collection: IMMDeviceCollection = unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }
        .map_err(|error| format!("audio endpoint enumeration failed: {error}"))?;
    let count = unsafe { collection.GetCount() }.map_err(|error| error.to_string())?;
    Ok(count as usize)
}

fn device_friendly_name(device: &IMMDevice) -> Option<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let mut value = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
    let pointer = unsafe { PropVariantToStringAlloc(&value) }.ok();
    let text = pointer.map(|pointer| {
        let text = unsafe { pointer.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(pointer.0.cast())) };
        text
    });
    unsafe {
        let _ = PropVariantClear(&mut value);
    }
    text.map(|name| name.trim().to_string()).filter(|name| !name.is_empty())
}

fn endpoint_id(device: &IMMDevice) -> Option<String> {
    let pointer = (unsafe { device.GetId() }).ok()?;
    let value = unsafe { pointer.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(pointer.0.cast())) };
    (!value.is_empty()).then_some(value)
}

fn device_id(device: &IMMDevice) -> String {
    endpoint_id(device).unwrap_or_else(|| "unknown".into())
}

fn parse_format(pointer: *const WAVEFORMATEX) -> Result<SourceFormat, String> {
    if pointer.is_null() {
        return Err("audio mix format is null".into());
    }
    // SAFETY: WASAPI returns a valid WAVEFORMATEX for the lifetime of the call.
    let format = unsafe { ptr::read_unaligned(pointer) };
    let (tag, bits) = if format.wFormatTag == 0xfffe {
        // SAFETY: the extensible tag promises a complete WAVEFORMATEXTENSIBLE.
        let extensible = unsafe { ptr::read_unaligned(pointer.cast::<WAVEFORMATEXTENSIBLE>()) };
        let pcm = GUID::from_values(1, 0, 0x10, [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
        let float = GUID::from_values(3, 0, 0x10, [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
        let sub_format = extensible.SubFormat;
        (
            if sub_format == float {
                3
            } else if sub_format == pcm {
                1
            } else {
                0
            },
            format.wBitsPerSample,
        )
    } else {
        (format.wFormatTag, format.wBitsPerSample)
    };
    let encoding = match (tag, bits) {
        (3, 32) => Encoding::F32,
        (1, 32) => Encoding::I32,
        (1, 16) => Encoding::I16,
        _ => return Err(format!("unsupported WASAPI mix format tag={tag} bits={bits}")),
    };
    let source = SourceFormat {
        rate: format.nSamplesPerSec,
        channels: format.nChannels,
        encoding,
    };
    source.validate()?;
    Ok(source)
}

fn drain_capture(
    shared: &Shared,
    endpoint: &mut ActiveEndpoint,
    converter: &mut Pcm16Converter,
    pending: &mut Vec<u8>,
) -> Result<(), String> {
    let capture: IAudioCaptureClient = unsafe { endpoint.client.GetService() }.map_err(|error| error.to_string())?;
    loop {
        let mut data = ptr::null_mut();
        let mut frames = 0u32;
        let mut flags = 0u32;
        unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
            .map_err(|error| error.to_string())?;
        if frames == 0 {
            break;
        }
        let bytes = frames as usize * endpoint.format.channels as usize * endpoint.format.encoding.bytes();
        let slice = if flags & 2 != 0 || data.is_null() {
            vec![0u8; bytes]
        } else {
            // SAFETY: the capture client guarantees this buffer for `frames`.
            unsafe { std::slice::from_raw_parts(data, bytes) }.to_vec()
        };
        pending.extend(converter.push(&slice));
        unsafe { capture.ReleaseBuffer(frames) }.map_err(|error| error.to_string())?;
        while pending.len() >= CHUNK_20MS_BYTES {
            let chunk: Vec<u8> = pending.drain(..CHUNK_20MS_BYTES).collect();
            if let Ok(mut input) = shared.input.lock() {
                input.push_drop_oldest(chunk);
            }
        }
    }
    Ok(())
}

fn fill_render(endpoint: &mut ActiveEndpoint, renderer: &mut RenderBuffer) -> Result<(), String> {
    let render: IAudioRenderClient = unsafe { endpoint.client.GetService() }.map_err(|error| error.to_string())?;
    let padding = unsafe { endpoint.client.GetCurrentPadding() }.map_err(|error| error.to_string())?;
    let frames = endpoint.buffer_frames.saturating_sub(padding);
    if frames == 0 {
        return Ok(());
    }
    let pointer = unsafe { render.GetBuffer(frames) }.map_err(|error| error.to_string())?;
    let bytes = frames as usize * endpoint.format.channels as usize * endpoint.format.encoding.bytes();
    // SAFETY: WASAPI grants exclusive access to this many bytes until ReleaseBuffer.
    let output = unsafe { std::slice::from_raw_parts_mut(pointer, bytes) };
    renderer.fill(output, endpoint.format, frames);
    unsafe { render.ReleaseBuffer(frames, 0) }.map_err(|error| error.to_string())
}

#[derive(Default)]
struct RenderBuffer {
    source: Vec<f32>,
    position: f64,
    underruns: u64,
}

impl RenderBuffer {
    fn push_pcm16(&mut self, pcm: &[u8], _format: SourceFormat) {
        if !pcm.len().is_multiple_of(2) {
            return;
        }
        for bytes in pcm.chunks_exact(2) {
            self.source
                .push(f32::from(i16::from_le_bytes(bytes.try_into().unwrap())) / 32_768.0);
        }
        let max = (TARGET_RATE * 2) as usize;
        if self.source.len() > max {
            let remove = self.source.len() - max;
            self.source.drain(..remove);
        }
    }

    fn clear(&mut self) {
        self.source.clear();
        self.position = 0.0;
    }

    fn fill(&mut self, output: &mut [u8], format: SourceFormat, frames: u32) {
        let step = f64::from(TARGET_RATE) / f64::from(format.rate);
        let channels = format.channels as usize;
        let sample_bytes = format.encoding.bytes();
        for frame in 0..frames as usize {
            let sample = if self.position + 1.0 < self.source.len() as f64 {
                let index = self.position.floor() as usize;
                let fraction = (self.position - index as f64) as f32;
                let a = self.source[index];
                let b = self.source[index + 1];
                a + (b - a) * fraction
            } else {
                self.underruns = self.underruns.saturating_add(1);
                0.0
            };
            if sample != 0.0 || self.position + 1.0 < self.source.len() as f64 {
                self.position += step;
            }
            let start = frame * channels * sample_bytes;
            for channel in 0..channels {
                let offset = start + channel * sample_bytes;
                write_sample(&mut output[offset..offset + sample_bytes], sample, format.encoding);
            }
        }
        let consumed = (self.position.floor() as usize).min(self.source.len());
        if consumed > 0 {
            self.source.drain(..consumed);
            self.position -= consumed as f64;
        }
    }
}

fn write_sample(output: &mut [u8], sample: f32, encoding: Encoding) {
    let sample = if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    match encoding {
        Encoding::F32 => output.copy_from_slice(&sample.to_le_bytes()),
        Encoding::I32 => {
            let value = (sample * 2_147_483_647.0).round() as i32;
            output.copy_from_slice(&value.to_le_bytes());
        }
        Encoding::I16 => {
            let value = (sample * 32_767.0).round() as i16;
            output.copy_from_slice(&value.to_le_bytes());
        }
        Encoding::U16 => {
            let value = ((sample * 32_767.0).round() as i32 + 32_768).clamp(0, 65_535) as u16;
            output.copy_from_slice(&value.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_converter_never_waits_and_writes_the_device_mix_format() {
        let format = SourceFormat {
            rate: 48_000,
            channels: 2,
            encoding: Encoding::F32,
        };
        let mut renderer = RenderBuffer::default();
        renderer.push_pcm16(&vec![0u8; 960], format);
        let mut output = vec![0u8; 480 * 2 * 4];
        renderer.fill(&mut output, format, 480);
        assert_eq!(renderer.underruns, 0);
        assert!(output.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn malformed_render_packets_are_ignored() {
        let format = SourceFormat {
            rate: 24_000,
            channels: 1,
            encoding: Encoding::I16,
        };
        let mut renderer = RenderBuffer::default();
        renderer.push_pcm16(&[1, 2, 3], format);
        let mut output = vec![0u8; 64];
        renderer.fill(&mut output, format, 32);
        assert!(renderer.underruns >= 32);
    }

    #[test]
    #[ignore = "requires real shared-mode capture and render endpoints"]
    fn real_wasapi_gate_opens_captures_plays_silence_and_releases() {
        let mut audio = WasapiDuplex::start().expect("real shared-mode endpoints did not open");
        let generation = audio.generation();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut input_chunks = 0usize;
        let mut input_bytes = 0usize;
        while std::time::Instant::now() < deadline && input_chunks < 8 {
            if let Some(pcm) = audio.next_input() {
                assert!(!pcm.is_empty());
                input_chunks += 1;
                input_bytes += pcm.len();
            } else {
                thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        assert!(input_chunks > 0, "the real capture endpoint produced no frames");

        audio
            .play(generation, vec![0u8; 960])
            .expect("silent PCM did not enter the real render queue");
        thread::sleep(std::time::Duration::from_millis(250));
        audio.interrupt(generation.saturating_add(1));
        assert!(
            audio.play(generation, vec![0u8; 960]).is_err(),
            "an old generation was accepted after the real interrupt"
        );
        let diagnostics: Vec<_> = std::iter::from_fn(|| audio.next_diagnostic())
            .map(|diagnostic| diagnostic.kind)
            .collect();
        audio.stop();

        eprintln!(
            "real WASAPI gate passed: input_chunks={input_chunks}; input_bytes={input_bytes}; diagnostics={diagnostics:?}"
        );
    }

    #[test]
    #[ignore = "requires a real shared-mode communications capture endpoint"]
    fn real_communications_capture_has_echo_cancellation_active() {
        let _com = ComApartment::initialize().expect("COM initialization failed");
        let (capture, _) = open_capture(None).expect("communications capture endpoint did not open");
        let state = echo_cancellation_state(&capture.client);
        eprintln!("communications capture echo cancellation state: {state:?}");
        assert_eq!(
            state,
            Some(AUDIO_EFFECT_STATE_ON),
            "Windows did not activate acoustic echo cancellation for the communications capture stream"
        );
    }
}
