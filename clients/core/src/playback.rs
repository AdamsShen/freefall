use std::collections::VecDeque;

/// One ordered chunk of model speech. The generation is local and changes on
/// every stream boundary, interruption and stop; the media sequence identifies
/// provider packets within that generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoicePacket {
    pub generation: u64,
    pub media_seq: u32,
    pub pcm: Vec<u8>,
}

/// Bounded playback admission. It never waits for the renderer: stale or
/// duplicate packets are rejected and a backlog drops its oldest chapters.
#[derive(Debug, Clone)]
pub struct PlaybackGate {
    generation: u64,
    max_packets: usize,
    last_seq: Option<u32>,
    queue: VecDeque<VoicePacket>,
    dropped_old: u64,
    rejected_stale: u64,
}

impl PlaybackGate {
    pub fn new(max_packets: usize) -> Self {
        Self {
            generation: 1,
            max_packets: max_packets.max(1),
            last_seq: None,
            queue: VecDeque::new(),
            dropped_old: 0,
            rejected_stale: 0,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    pub fn counters(&self) -> (u64, u64) {
        (self.dropped_old, self.rejected_stale)
    }

    pub fn begin_stream(&mut self) -> u64 {
        self.invalidate()
    }

    pub fn invalidate(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1).max(1);
        self.last_seq = None;
        self.queue.clear();
        self.generation
    }

    /// Align with the app controller before a stream or stop command. The
    /// controller owns the app-wide generation because it must mute locally
    /// before a session worker can run a command.
    pub fn set_generation(&mut self, generation: u64) -> u64 {
        self.generation = generation.max(1);
        self.last_seq = None;
        self.queue.clear();
        self.generation
    }

    pub fn push_current(&mut self, media_seq: u32, pcm: &[u8]) -> Result<(), &'static str> {
        if pcm.is_empty() || !pcm.len().is_multiple_of(2) {
            return Err("voice packet is not PCM16");
        }
        if self.last_seq.is_some_and(|last| media_seq <= last) {
            self.rejected_stale += 1;
            return Err("voice packet is duplicate or out of order");
        }
        self.last_seq = Some(media_seq);
        self.queue.push_back(VoicePacket {
            generation: self.generation,
            media_seq,
            pcm: pcm.to_vec(),
        });
        while self.queue.len() > self.max_packets {
            self.queue.pop_front();
            self.dropped_old += 1;
        }
        Ok(())
    }

    pub fn take(&mut self) -> Vec<VoicePacket> {
        self.queue.drain(..).collect()
    }
}

impl Default for PlaybackGate {
    fn default() -> Self {
        Self::new(128)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidate_discards_every_old_generation_and_resets_sequence() {
        let mut gate = PlaybackGate::default();
        gate.push_current(4, &[1, 0]).unwrap();
        gate.push_current(5, &[2, 0]).unwrap();
        let generation = gate.begin_stream();
        assert!(gate.take().is_empty());
        gate.push_current(4, &[3, 0]).unwrap();
        let packets = gate.take();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].generation, generation);
        assert_eq!(packets[0].media_seq, 4);
        assert_eq!(packets[0].pcm, [3, 0]);
    }

    #[test]
    fn duplicate_and_out_of_order_packets_are_rejected() {
        let mut gate = PlaybackGate::default();
        gate.push_current(8, &[1, 0]).unwrap();
        assert!(gate.push_current(8, &[2, 0]).is_err());
        assert!(gate.push_current(7, &[2, 0]).is_err());
        assert_eq!(gate.counters(), (0, 2));
    }

    #[test]
    fn growth_drops_the_oldest_audio_and_never_waits() {
        let mut gate = PlaybackGate::new(2);
        for seq in 1..=4 {
            gate.push_current(seq, &[seq as u8, 0]).unwrap();
        }
        let packets = gate.take();
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0].media_seq, 3);
        assert_eq!(packets[1].media_seq, 4);
        assert_eq!(gate.counters().0, 2);
    }

    #[test]
    fn malformed_pcm_is_never_admitted() {
        let mut gate = PlaybackGate::default();
        assert!(gate.push_current(1, &[1, 2, 3]).is_err());
        assert!(gate.push_current(2, &[]).is_err());
        assert!(gate.take().is_empty());
    }

    #[test]
    fn controller_generation_replaces_and_clears_the_session_gate() {
        let mut gate = PlaybackGate::default();
        gate.push_current(7, &[1, 0]).unwrap();
        assert_eq!(gate.set_generation(42), 42);
        assert!(gate.take().is_empty());
        gate.push_current(7, &[2, 0]).unwrap();
        let packets = gate.take();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].generation, 42);
        assert_eq!(packets[0].pcm, [2, 0]);
    }
}
