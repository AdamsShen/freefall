//! Continuous shared-mode WASAPI capture and render. COM objects are created,
//! used and released only on the dedicated audio thread.

use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture, eConsole,
    eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects};
use windows::core::GUID;

use crate::audio::{AudioDiagnostic, DuplexAudio};
use crate::live::{BoundedFifo, CHUNK_20MS_BYTES, Encoding, Pcm16Converter, SourceFormat, TARGET_RATE};

const BUFFER_DURATION_100NS: i64 = 10_000_000;
const WAIT_MS: u32 = 10;
const MAX_RENDER_PACKETS: usize = 64;
const MAX_INPUT_CHUNKS: usize = 32;
const MAX_NOTICES: usize = 32;

#[derive(Debug, Clone)]
pub struct AudioNotice {
    pub kind: String,
    pub detail: String,
}

struct Shared {
    input: Mutex<BoundedFifo<Vec<u8>>>,
    notices: Mutex<BoundedFifo<AudioNotice>>,
    generation: AtomicU64,
    stopping: AtomicBool,
}

enum RenderCommand {
    Play { generation: u64, pcm: Vec<u8> },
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
    pub fn start() -> Result<Self, String> {
        let shared = Arc::new(Shared {
            input: Mutex::new(BoundedFifo::new(MAX_INPUT_CHUNKS)),
            notices: Mutex::new(BoundedFifo::new(MAX_NOTICES)),
            generation: AtomicU64::new(1),
            stopping: AtomicBool::new(false),
        });
        let (commands, receiver) = mpsc::sync_channel(MAX_RENDER_PACKETS);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker_shared = shared.clone();
        let join = thread::Builder::new()
            .name("freefall-wasapi".into())
            .spawn(move || audio_thread(worker_shared, receiver, ready_tx))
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

fn audio_thread(shared: Arc<Shared>, commands: Receiver<RenderCommand>, ready: SyncSender<Result<(), String>>) {
    // SAFETY: this dedicated thread initializes and uninitializes its own MTA.
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if initialized.is_err() {
        let _ = ready.send(Err(format!("audio COM initialization failed: {initialized:?}")));
        return;
    }
    let mut initial = match open_endpoints() {
        Ok(endpoints) => endpoints,
        Err(error) => {
            let _ = ready.send(Err(error));
            // SAFETY: balances the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
            return;
        }
    };
    let _ = ready.send(Ok(()));

    let mut renderer = RenderBuffer::default();
    let mut capturing = unsafe { initial.capture.client.Start().is_ok() };
    let mut rendering = unsafe { initial.render.client.Start().is_ok() };
    let mut capture_converter = Pcm16Converter::new(initial.capture.format).unwrap_or_else(|_| {
        Pcm16Converter::new(SourceFormat {
            rate: 24_000,
            channels: 1,
            encoding: Encoding::I16,
        })
        .expect("fixed audio format")
    });
    let mut capture_pending = Vec::new();
    if !capturing || !rendering {
        notice(&shared, "audio_start_failed", "a shared-mode endpoint did not start");
    }
    let mut checked_defaults = Instant::now();
    let mut last_reconnect = Instant::now();
    let mut current_generation = shared.generation.load(Ordering::SeqCst);

    while !shared.stopping.load(Ordering::SeqCst) {
        loop {
            match commands.try_recv() {
                Ok(RenderCommand::Play { generation, pcm })
                    if generation == current_generation && capturing && rendering =>
                {
                    renderer.push_pcm16(&pcm, initial.render.format);
                }
                Ok(RenderCommand::Play { .. }) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    shared.stopping.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
        let observed_generation = shared.generation.load(Ordering::SeqCst);
        if observed_generation != current_generation {
            current_generation = observed_generation;
            renderer.clear();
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
            && let Err(error) = drain_capture(
                &shared,
                &mut initial.capture,
                &mut capture_converter,
                &mut capture_pending,
            )
        {
            notice(&shared, "capture_recovering", &error);
            flush_audio(&shared, &mut renderer);
            last_reconnect = Instant::now();
            if let Ok(endpoints) = reopen_and_replace(&mut initial, &mut capturing, &mut rendering) {
                renderer = RenderBuffer::default();
                capture_converter = Pcm16Converter::new(initial.capture.format).unwrap();
                capture_pending.clear();
                current_generation = shared.generation.load(Ordering::SeqCst);
                notice(&shared, "audio_recovered", &endpoints);
            } else {
                notice(&shared, "audio_silent", "capture and render remain stopped");
            }
        }
        if rendering && let Err(error) = fill_render(&mut initial.render, &mut renderer) {
            notice(&shared, "render_recovering", &error);
            flush_audio(&shared, &mut renderer);
            last_reconnect = Instant::now();
            if let Ok(endpoints) = reopen_and_replace(&mut initial, &mut capturing, &mut rendering) {
                renderer = RenderBuffer::default();
                capture_converter = Pcm16Converter::new(initial.capture.format).unwrap();
                capture_pending.clear();
                current_generation = shared.generation.load(Ordering::SeqCst);
                notice(&shared, "audio_recovered", &endpoints);
            } else {
                notice(&shared, "audio_silent", "capture and render remain stopped");
            }
        }

        if (!capturing || !rendering) && last_reconnect.elapsed() >= Duration::from_secs(1) {
            last_reconnect = Instant::now();
            match reopen_and_replace(&mut initial, &mut capturing, &mut rendering) {
                Ok(endpoints) => {
                    renderer = RenderBuffer::default();
                    capture_converter = Pcm16Converter::new(initial.capture.format).unwrap();
                    capture_pending.clear();
                    current_generation = shared.generation.load(Ordering::SeqCst);
                    notice(&shared, "audio_recovered", &endpoints);
                }
                Err(error) => notice(&shared, "audio_retry_failed", &error),
            }
        }

        if checked_defaults.elapsed() >= Duration::from_millis(500) {
            checked_defaults = Instant::now();
            match default_ids() {
                Ok((capture, render)) if capture != initial.capture.device_id || render != initial.render.device_id => {
                    notice(&shared, "default_device_changed", "reopening the new default endpoints");
                    if let Ok(endpoints) = reopen_and_replace(&mut initial, &mut capturing, &mut rendering) {
                        renderer = RenderBuffer::default();
                        capture_converter = Pcm16Converter::new(initial.capture.format).unwrap();
                        capture_pending.clear();
                        current_generation = shared.generation.load(Ordering::SeqCst);
                        notice(&shared, "audio_recovered", &endpoints);
                    }
                }
                Ok(_) => {}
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
    // SAFETY: matches this thread's successful CoInitializeEx.
    unsafe { CoUninitialize() };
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
}

fn open_endpoints() -> Result<Endpoints, String> {
    let (capture, render) = open_pair()?;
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
    })
}

struct Opened {
    client: IAudioClient,
    event: Event,
    buffer_frames: u32,
    format: SourceFormat,
    device_id: String,
}

fn open_pair() -> Result<(Opened, Opened), String> {
    let capture = open_one(eCapture)?;
    let render = open_one(eRender)?;
    Ok((capture, render))
}

fn open_one(flow: windows::Win32::Media::Audio::EDataFlow) -> Result<Opened, String> {
    // Every call is assigned to an interface owned by this thread. No COM
    // interface crosses the thread boundary.
    let device = default_device(flow)?;
    let device_id = device_id(&device);
    let client: IAudioClient =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|error| format!("audio activate failed: {error}"))?;
    let format_ptr = unsafe { client.GetMixFormat() }.map_err(|error| error.to_string())?;
    let format = parse_format(format_ptr)?;
    let event = Event::create()?;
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

fn reopen_and_replace(active: &mut Endpoints, capturing: &mut bool, rendering: &mut bool) -> Result<String, String> {
    *capturing = false;
    *rendering = false;
    unsafe {
        let _ = active.capture.client.Stop();
        let _ = active.capture.client.Reset();
        let _ = active.render.client.Stop();
        let _ = active.render.client.Reset();
    }
    let (capture, render) = open_pair()?;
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
    *capturing = unsafe { active.capture.client.Start().is_ok() };
    *rendering = unsafe { active.render.client.Start().is_ok() };
    if !*capturing || !*rendering {
        return Err("reopened endpoint did not start".into());
    }
    Ok(detail)
}

fn default_device(flow: windows::Win32::Media::Audio::EDataFlow) -> Result<IMMDevice, String> {
    let enumerator: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|error| format!("audio enumerator failed: {error}"))?;
    unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) }
        .map_err(|error| format!("no default audio endpoint: {error}"))
}

fn device_id(device: &IMMDevice) -> String {
    let Ok(pointer) = (unsafe { device.GetId() }) else {
        return "unknown".into();
    };
    let value = unsafe { pointer.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(pointer.0.cast())) };
    value
}

fn default_ids() -> Result<(String, String), String> {
    Ok((
        device_id(&default_device(eCapture)?),
        device_id(&default_device(eRender)?),
    ))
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
}
