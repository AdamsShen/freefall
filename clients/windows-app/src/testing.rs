use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use freefall_protocol::BrainEvent;

use crate::audio::{AudioDiagnostic, DuplexAudio};
use crate::runtime::Clock;

#[derive(Debug, Default)]
pub struct FakeClock(AtomicU64);

impl FakeClock {
    pub fn new(millis: u64) -> Self {
        Self(AtomicU64::new(millis))
    }

    pub fn set(&self, millis: u64) {
        self.0.store(millis, Ordering::SeqCst);
    }

    pub fn advance(&self, millis: u64) {
        self.0.fetch_add(millis, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn unix_millis(&self) -> u128 {
        u128::from(self.0.load(Ordering::SeqCst))
    }
}

#[derive(Default)]
struct BrainState {
    events: VecDeque<String>,
    injected_errors: VecDeque<String>,
    received: Vec<String>,
}

#[derive(Default)]
pub struct FakeBrain {
    state: Mutex<BrainState>,
}

impl FakeBrain {
    pub fn push_event(&self, json: impl Into<String>) {
        self.state.lock().unwrap().events.push_back(json.into());
    }

    pub fn inject_disconnect(&self, reason: impl Into<String>) {
        self.state.lock().unwrap().injected_errors.push_back(reason.into());
    }

    pub fn receive(&self, payload: impl Into<String>) {
        self.state.lock().unwrap().received.push(payload.into());
    }

    pub fn next(&self) -> Result<Option<BrainEvent>, String> {
        let mut state = self.state.lock().unwrap();
        if let Some(error) = state.injected_errors.pop_front() {
            return Err(error);
        }
        let Some(json) = state.events.pop_front() else {
            return Ok(None);
        };
        BrainEvent::parse(&json).map(Some)
    }

    pub fn received(&self) -> Vec<String> {
        self.state.lock().unwrap().received.clone()
    }
}

#[derive(Default)]
struct AudioState {
    input: VecDeque<Vec<u8>>,
    output: VecDeque<Vec<u8>>,
    generation: u64,
    interrupts: u64,
    capture_open: bool,
    render_open: bool,
}

#[derive(Default, Clone)]
pub struct FakeAudioDevice {
    state: Arc<Mutex<AudioState>>,
}

impl FakeAudioDevice {
    pub fn open_capture(&self) {
        let mut state = self.state.lock().unwrap();
        state.capture_open = true;
    }

    pub fn open_render(&self) {
        let mut state = self.state.lock().unwrap();
        state.render_open = true;
    }

    pub fn push_capture(&self, pcm: impl Into<Vec<u8>>) {
        self.state.lock().unwrap().input.push_back(pcm.into());
    }

    pub fn push_output(&self, generation: u64, pcm: impl Into<Vec<u8>>) {
        let mut state = self.state.lock().unwrap();
        if generation == state.generation {
            state.output.push_back(pcm.into());
        }
    }

    pub fn interrupt(&self, next_generation: u64) {
        let mut state = self.state.lock().unwrap();
        state.generation = next_generation;
        state.output.clear();
        state.interrupts += 1;
    }

    pub fn next_capture(&self) -> Option<Vec<u8>> {
        self.state.lock().unwrap().input.pop_front()
    }

    pub fn next_output(&self) -> Option<Vec<u8>> {
        self.state.lock().unwrap().output.pop_front()
    }

    pub fn counters(&self) -> (u64, u64, bool, bool) {
        let state = self.state.lock().unwrap();
        (
            state.generation,
            state.interrupts,
            state.capture_open,
            state.render_open,
        )
    }
}

impl DuplexAudio for FakeAudioDevice {
    fn next_input(&self) -> Option<Vec<u8>> {
        self.next_capture()
    }

    fn play(&self, generation: u64, pcm: Vec<u8>) -> Result<(), String> {
        let current = self.state.lock().unwrap().generation;
        if generation != current {
            return Err("stale playback generation".into());
        }
        self.push_output(generation, pcm);
        Ok(())
    }

    fn interrupt(&self, generation: u64) {
        FakeAudioDevice::interrupt(self, generation);
    }

    fn stop(&mut self) {
        let mut state = self.state.lock().unwrap();
        state.capture_open = false;
        state.render_open = false;
        state.output.clear();
    }

    fn next_diagnostic(&self) -> Option<AudioDiagnostic> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderScene {
    pub generation: u64,
    pub shapes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedFrame {
    pub generation: u64,
    pub shapes: usize,
}

#[derive(Default)]
struct RendererState {
    submitted: VecDeque<RenderScene>,
    rendered: Vec<RenderedFrame>,
    fail_next: bool,
}

#[derive(Default)]
pub struct FakeRenderer {
    state: Mutex<RendererState>,
}

impl FakeRenderer {
    pub fn submit(&self, scene: RenderScene) {
        self.state.lock().unwrap().submitted.push_back(scene);
    }

    pub fn fail_next_frame(&self) {
        self.state.lock().unwrap().fail_next = true;
    }

    pub fn render_next(&self) -> Result<Option<RenderedFrame>, String> {
        let mut state = self.state.lock().unwrap();
        if state.fail_next {
            state.fail_next = false;
            return Err("injected renderer failure".into());
        }
        let Some(scene) = state.submitted.pop_front() else {
            return Ok(None);
        };
        let frame = RenderedFrame {
            generation: scene.generation,
            shapes: scene.shapes,
        };
        state.rendered.push(frame.clone());
        Ok(Some(frame))
    }

    pub fn rendered(&self) -> Vec<RenderedFrame> {
        self.state.lock().unwrap().rendered.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_clock_is_deterministic() {
        let clock = FakeClock::new(100);
        assert_eq!(clock.unix_millis(), 100);
        clock.advance(25);
        assert_eq!(clock.unix_millis(), 125);
        clock.set(9);
        assert_eq!(clock.unix_millis(), 9);
    }

    #[test]
    fn fake_brain_queues_events_and_injects_faults_in_order() {
        let brain = FakeBrain::default();
        brain.push_event(r#"{"type":"clock.report","data":{"cmd_id":"c1","obs":2.5}}"#);
        brain.receive("input.text.append");
        assert!(matches!(brain.next().unwrap(), Some(BrainEvent::ClockReport(_))));
        brain.inject_disconnect("socket closed");
        assert_eq!(brain.next().unwrap_err(), "socket closed");
        assert_eq!(brain.next().unwrap(), None);
        assert_eq!(brain.received(), vec!["input.text.append"]);
    }

    #[test]
    fn audio_interrupt_discards_every_old_generation_packet() {
        let device = FakeAudioDevice::default();
        device.open_capture();
        device.open_render();
        device.push_capture(vec![1, 0, 2, 0]);
        device.push_output(1, vec![3, 0]);
        device.push_output(1, vec![4, 0]);
        device.interrupt(2);
        device.push_output(1, vec![5, 0]);
        device.push_output(2, vec![6, 0]);
        assert_eq!(device.next_capture(), Some(vec![1, 0, 2, 0]));
        assert_eq!(device.next_output(), Some(vec![6, 0]));
        assert_eq!(device.next_output(), None);
        assert_eq!(device.counters(), (2, 1, true, true));
    }

    #[test]
    fn renderer_failure_leaves_the_next_scene_recoverable() {
        let renderer = FakeRenderer::default();
        renderer.submit(RenderScene {
            generation: 1,
            shapes: 2,
        });
        renderer.fail_next_frame();
        assert!(renderer.render_next().is_err());
        assert_eq!(
            renderer.render_next().unwrap(),
            Some(RenderedFrame {
                generation: 1,
                shapes: 2
            })
        );
        assert_eq!(renderer.rendered().len(), 1);
    }
}
