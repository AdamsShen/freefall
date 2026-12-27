use std::collections::VecDeque;

use freefall_client_core::playback::PlaybackGate;
use freefall_protocol::{LiveActivity, LiveState, LiveTranscript, Speaker};
use serde::Serialize;

pub const TARGET_RATE: u32 = 24_000;
pub const TARGET_CHANNELS: u16 = 1;
pub const CHUNK_20MS_BYTES: usize = 960;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    F32,
    I32,
    I16,
    U16,
}

impl Encoding {
    pub fn bytes(self) -> usize {
        match self {
            Self::F32 | Self::I32 => 4,
            Self::I16 | Self::U16 => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceFormat {
    pub rate: u32,
    pub channels: u16,
    pub encoding: Encoding,
}

impl SourceFormat {
    pub fn validate(self) -> Result<(), String> {
        if self.rate == 0 {
            return Err("audio sample rate must be non-zero".into());
        }
        if self.channels == 0 || self.channels > 32 {
            return Err("audio channel count must be between 1 and 32".into());
        }
        Ok(())
    }
}

/// Streaming conversion from the device mix format to the brain's one wire
/// format: 24 kHz, mono, signed PCM16 little endian. Partial device frames are
/// retained, so arbitrary callback boundaries produce the same samples.
pub struct Pcm16Converter {
    source: SourceFormat,
    bytes: Vec<u8>,
    mono: Vec<f32>,
    position: f64,
}

impl Pcm16Converter {
    pub fn new(source: SourceFormat) -> Result<Self, String> {
        source.validate()?;
        Ok(Self {
            source,
            bytes: Vec::new(),
            mono: Vec::new(),
            position: 0.0,
        })
    }

    pub fn push(&mut self, input: &[u8]) -> Vec<u8> {
        self.bytes.extend_from_slice(input);
        let frame_bytes = self.source.channels as usize * self.source.encoding.bytes();
        let complete = self.bytes.len() / frame_bytes * frame_bytes;
        for frame in self.bytes[..complete].chunks_exact(frame_bytes) {
            let mut sum = 0.0f32;
            for sample in frame.chunks_exact(self.source.encoding.bytes()) {
                sum += decode_sample(sample, self.source.encoding);
            }
            self.mono.push(sum / f32::from(self.source.channels));
        }
        self.bytes.drain(..complete);
        self.resample(false)
    }

    pub fn finish(&mut self) -> Vec<u8> {
        self.bytes.clear();
        self.resample(true)
    }

    fn resample(&mut self, flush: bool) -> Vec<u8> {
        let step = f64::from(self.source.rate) / f64::from(TARGET_RATE);
        let mut output = Vec::new();
        loop {
            let current = self.mono.len() as f64;
            if self.position >= current || (!flush && self.position + 1.0 >= current) {
                break;
            }
            let index = self.position.floor() as usize;
            let fraction = (self.position - index as f64) as f32;
            let first = self.mono[index];
            let second = self.mono.get(index + 1).copied().unwrap_or(first);
            let sample = first + (second - first) * fraction;
            output.extend_from_slice(&float_to_i16(sample).to_le_bytes());
            self.position += step;
        }
        let consumed = self.position.floor() as usize;
        if consumed > 0 {
            let consumed = consumed.min(self.mono.len());
            self.mono.drain(..consumed);
            self.position -= consumed as f64;
        }
        if flush {
            self.position = 0.0;
        }
        output
    }
}

fn decode_sample(bytes: &[u8], encoding: Encoding) -> f32 {
    match encoding {
        Encoding::F32 => f32::from_le_bytes(bytes.try_into().unwrap()),
        Encoding::I32 => i32::from_le_bytes(bytes.try_into().unwrap()) as f32 / 2_147_483_648.0,
        Encoding::I16 => f32::from(i16::from_le_bytes(bytes.try_into().unwrap())) / 32_768.0,
        Encoding::U16 => (f32::from(u16::from_le_bytes(bytes.try_into().unwrap())) - 32_768.0) / 32_768.0,
    }
}

fn float_to_i16(sample: f32) -> i16 {
    if !sample.is_finite() {
        return 0;
    }
    (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16
}

/// Bounded producer/consumer FIFO. A slow consumer never blocks a callback:
/// overflow sacrifices the oldest buffered chunks.
#[derive(Debug, Clone)]
pub struct BoundedFifo<T> {
    items: VecDeque<T>,
    capacity: usize,
    dropped: u64,
}

impl<T> BoundedFifo<T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            items: VecDeque::with_capacity(capacity),
            capacity: capacity.max(1),
            dropped: 0,
        }
    }

    pub fn push_drop_oldest(&mut self, item: T) {
        while self.items.len() >= self.capacity {
            self.items.pop_front();
            self.dropped += 1;
        }
        self.items.push_back(item);
    }

    pub fn pop(&mut self) -> Option<T> {
        self.items.pop_front()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LivePhase {
    Off,
    AwaitingConsent,
    Starting,
    On,
    SilentObserving,
    Interrupted,
    Stopping,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StopPlan {
    pub block_new_input: bool,
    pub mute_playback: bool,
    pub stop_capture: bool,
    pub send_live_stop: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveLine {
    pub role: String,
    pub text: String,
    #[serde(rename = "final")]
    pub final_: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveUi {
    pub phase: LivePhase,
    pub provider: Option<String>,
    pub fps: Option<f64>,
    pub audio_rate: Option<u32>,
    pub user_active: bool,
    pub agent_active: bool,
    pub generation: u64,
    pub transcripts: Vec<LiveLine>,
    pub error: Option<String>,
}

/// Client-side Live state. It never marks the stream as live before the brain
/// acknowledges it and it advances playback generation locally before any
/// stop or disconnect request leaves the process.
pub struct LiveSession {
    phase: LivePhase,
    provider: Option<String>,
    fps: Option<f64>,
    audio_rate: Option<u32>,
    user_active: bool,
    agent_active: bool,
    playback: PlaybackGate,
    transcripts: VecDeque<LiveLine>,
    error: Option<String>,
}

impl Default for LiveSession {
    fn default() -> Self {
        Self {
            phase: LivePhase::Off,
            provider: None,
            fps: None,
            audio_rate: None,
            user_active: false,
            agent_active: false,
            playback: PlaybackGate::default(),
            transcripts: VecDeque::new(),
            error: None,
        }
    }
}

impl LiveSession {
    pub fn request_start(&mut self, consented: bool) {
        self.playback.begin_stream();
        self.user_active = false;
        self.agent_active = false;
        self.transcripts.clear();
        self.error = None;
        self.phase = if consented {
            LivePhase::Starting
        } else {
            LivePhase::AwaitingConsent
        };
    }

    pub fn grant_consent(&mut self) -> bool {
        if self.phase != LivePhase::AwaitingConsent {
            return false;
        }
        self.phase = LivePhase::Starting;
        true
    }

    pub fn apply_brain_state(&mut self, state: &LiveState) {
        self.provider = state.provider.clone();
        self.fps = state.fps;
        self.audio_rate = state.audio_rate;
        if state.on {
            if matches!(
                self.phase,
                LivePhase::Starting | LivePhase::SilentObserving | LivePhase::Interrupted
            ) {
                self.phase = if self.user_active || self.agent_active {
                    LivePhase::On
                } else {
                    LivePhase::SilentObserving
                };
            }
            self.error = None;
        } else {
            self.playback.invalidate();
            self.user_active = false;
            self.agent_active = false;
            self.transcripts.clear();
            self.phase = if state.error.is_some() {
                LivePhase::Failed
            } else {
                LivePhase::Off
            };
            self.error = state.error.clone();
        }
    }

    pub fn apply_activity(&mut self, activity: &LiveActivity) {
        match activity.who {
            Speaker::User => self.user_active = activity.active,
            Speaker::Agent => self.agent_active = activity.active,
        }
        if activity.interrupted == Some(true) {
            self.interrupt();
            return;
        }
        if matches!(
            self.phase,
            LivePhase::On | LivePhase::SilentObserving | LivePhase::Interrupted
        ) {
            self.phase = if self.user_active || self.agent_active {
                LivePhase::On
            } else {
                LivePhase::SilentObserving
            };
        }
    }

    pub fn apply_transcript(&mut self, transcript: &LiveTranscript) {
        let text: String = transcript.text.chars().take(4_000).collect();
        if text.is_empty() {
            return;
        }
        let line = LiveLine {
            role: match transcript.role {
                Speaker::User => "user".into(),
                Speaker::Agent => "agent".into(),
            },
            text,
            final_: transcript.is_final.unwrap_or(false),
        };
        if let Some(previous) = self.transcripts.back_mut()
            && previous.role == line.role
            && !previous.final_
        {
            *previous = line;
            return;
        }
        if self.transcripts.len() >= 100 {
            self.transcripts.pop_front();
        }
        self.transcripts.push_back(line);
    }

    pub fn interrupt(&mut self) {
        self.playback.invalidate();
        self.agent_active = false;
        if !matches!(self.phase, LivePhase::Off | LivePhase::Stopping) {
            self.phase = LivePhase::Interrupted;
        }
    }

    pub fn stop(&mut self) -> StopPlan {
        self.playback.invalidate();
        self.phase = LivePhase::Stopping;
        self.user_active = false;
        self.agent_active = false;
        self.transcripts.clear();
        StopPlan {
            block_new_input: true,
            mute_playback: true,
            stop_capture: true,
            send_live_stop: true,
        }
    }

    pub fn finish_stop(&mut self) {
        self.playback.invalidate();
        self.transcripts.clear();
        self.phase = LivePhase::Off;
    }

    pub fn disconnected(&mut self, reason: impl Into<String>) {
        self.playback.invalidate();
        self.transcripts.clear();
        self.phase = LivePhase::Failed;
        self.error = Some(reason.into());
        self.user_active = false;
        self.agent_active = false;
    }

    pub fn ui(&self) -> LiveUi {
        LiveUi {
            phase: self.phase,
            provider: self.provider.clone(),
            fps: self.fps,
            audio_rate: self.audio_rate,
            user_active: self.user_active,
            agent_active: self.agent_active,
            generation: self.playback.generation(),
            transcripts: self.transcripts.iter().cloned().collect(),
            error: self.error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo48k_frames(count: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        for index in 0..count {
            let value = if index % 2 == 0 { 0.5f32 } else { -0.5f32 };
            bytes.extend_from_slice(&value.to_le_bytes());
            bytes.extend_from_slice(&(-value).to_le_bytes());
        }
        bytes
    }

    #[test]
    fn streaming_resample_matches_one_shot_at_arbitrary_chunk_boundaries() {
        let source = SourceFormat {
            rate: 48_000,
            channels: 2,
            encoding: Encoding::F32,
        };
        let input = stereo48k_frames(2_000);
        let mut one_shot = Pcm16Converter::new(source).unwrap();
        let mut expected = one_shot.push(&input);
        expected.extend(one_shot.finish());

        let mut streamed = Pcm16Converter::new(source).unwrap();
        let mut actual = Vec::new();
        for chunk in input.chunks(777) {
            actual.extend(streamed.push(chunk));
        }
        actual.extend(streamed.finish());
        assert_eq!(actual, expected);
        assert_eq!(actual.len(), 2_000);
    }

    #[test]
    fn pcm16_and_unsigned_formats_convert_to_the_wire_rate() {
        let source = SourceFormat {
            rate: 24_000,
            channels: 1,
            encoding: Encoding::I16,
        };
        let mut converter = Pcm16Converter::new(source).unwrap();
        let mut output = converter.push(&(-16_384i16).to_le_bytes());
        output.extend(converter.finish());
        assert_eq!(output, (-16_384i16).to_le_bytes());

        let source = SourceFormat {
            rate: 24_000,
            channels: 1,
            encoding: Encoding::U16,
        };
        let mut converter = Pcm16Converter::new(source).unwrap();
        let mut output = converter.push(&32_768u16.to_le_bytes());
        output.extend(converter.finish());
        assert_eq!(i16::from_le_bytes(output.try_into().unwrap()), 0);
    }

    #[test]
    fn bounded_fifo_never_grows_and_counts_dropped_old_chunks() {
        let mut fifo = BoundedFifo::new(2);
        fifo.push_drop_oldest(1);
        fifo.push_drop_oldest(2);
        fifo.push_drop_oldest(3);
        assert_eq!(fifo.len(), 2);
        assert_eq!(fifo.dropped(), 1);
        assert_eq!(fifo.pop(), Some(2));
        assert_eq!(fifo.pop(), Some(3));
    }

    #[test]
    fn start_waits_for_brain_and_stop_invalidates_audio_locally_first() {
        let mut live = LiveSession::default();
        live.request_start(false);
        assert_eq!(live.ui().phase, LivePhase::AwaitingConsent);
        assert!(live.grant_consent());
        assert_eq!(live.ui().phase, LivePhase::Starting);
        live.apply_brain_state(&LiveState {
            on: true,
            provider: Some("fake".into()),
            fps: Some(2.0),
            audio_rate: Some(24_000),
            error: None,
        });
        assert_eq!(live.ui().phase, LivePhase::SilentObserving);
        let generation = live.ui().generation;
        let plan = live.stop();
        assert!(plan.block_new_input && plan.mute_playback && plan.stop_capture && plan.send_live_stop);
        assert!(live.ui().generation > generation);
        assert_eq!(live.ui().phase, LivePhase::Stopping);
    }

    #[test]
    fn interruption_and_disconnect_advance_generation_and_clear_activity() {
        let mut live = LiveSession::default();
        live.request_start(true);
        live.apply_brain_state(&LiveState {
            on: true,
            provider: None,
            fps: None,
            audio_rate: None,
            error: None,
        });
        live.apply_activity(&LiveActivity {
            who: Speaker::Agent,
            active: true,
            interrupted: None,
        });
        let before = live.ui().generation;
        live.apply_activity(&LiveActivity {
            who: Speaker::Agent,
            active: false,
            interrupted: Some(true),
        });
        assert_eq!(live.ui().phase, LivePhase::Interrupted);
        assert!(live.ui().generation > before);
        let before = live.ui().generation;
        live.disconnected("socket closed");
        assert_eq!(live.ui().phase, LivePhase::Failed);
        assert!(live.ui().generation > before);
        assert!(!live.ui().agent_active);
    }

    #[test]
    fn transcript_updates_are_bounded_and_partial_lines_are_replaced() {
        let mut live = LiveSession::default();
        live.apply_transcript(&LiveTranscript {
            role: Speaker::User,
            text: "hel".into(),
            is_final: Some(false),
        });
        live.apply_transcript(&LiveTranscript {
            role: Speaker::User,
            text: "hello".into(),
            is_final: Some(true),
        });
        assert_eq!(live.ui().transcripts.len(), 1);
        assert_eq!(live.ui().transcripts[0].text, "hello");
        for index in 0..120 {
            live.apply_transcript(&LiveTranscript {
                role: Speaker::Agent,
                text: format!("line {index}"),
                is_final: Some(true),
            });
        }
        assert_eq!(live.ui().transcripts.len(), 100);
    }

    #[test]
    fn stale_transcripts_are_cleared_when_live_stops_disconnects_or_turns_off() {
        let mut live = LiveSession::default();
        let line = |text: &str| LiveTranscript {
            role: Speaker::Agent,
            text: text.into(),
            is_final: Some(true),
        };
        live.request_start(true);
        live.apply_transcript(&line("没问题，这就帮你打开微信。"));
        assert_eq!(live.ui().transcripts.len(), 1);
        live.stop();
        assert!(live.ui().transcripts.is_empty());

        live.apply_brain_state(&LiveState {
            on: true,
            provider: None,
            fps: None,
            audio_rate: None,
            error: None,
        });
        live.apply_transcript(&line("让我看看桌面。"));
        live.disconnected("socket closed");
        assert!(live.ui().transcripts.is_empty());

        live.request_start(true);
        live.apply_brain_state(&LiveState {
            on: true,
            provider: None,
            fps: None,
            audio_rate: None,
            error: None,
        });
        live.apply_transcript(&line("旧的转录"));
        live.apply_brain_state(&LiveState {
            on: false,
            provider: None,
            fps: None,
            audio_rate: None,
            error: None,
        });
        assert!(live.ui().transcripts.is_empty());
    }
}
