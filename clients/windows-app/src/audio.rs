use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct AudioDiagnostic {
    pub kind: String,
    pub detail: String,
}

/// The controller only sees bounded PCM pipes and local generation control.
/// Implementations own all device and COM objects on their own worker thread.
pub trait DuplexAudio: Send {
    fn next_input(&self) -> Option<Vec<u8>>;
    fn play(&self, generation: u64, pcm: Vec<u8>) -> Result<(), String>;
    fn interrupt(&self, generation: u64);
    fn select_microphone(&self, _device_id: Option<&str>) -> Result<(), String> {
        Ok(())
    }
    fn stop(&mut self);
    fn next_diagnostic(&self) -> Option<AudioDiagnostic>;
}

pub type AudioFactory = Arc<dyn Fn() -> Result<Box<dyn DuplexAudio>, String> + Send + Sync>;

pub fn unavailable() -> AudioFactory {
    #[cfg(windows)]
    {
        Arc::new(|| {
            let backend = crate::audio_win::WasapiDuplex::start()?;
            Ok(Box::new(backend) as Box<dyn DuplexAudio>)
        })
    }
    #[cfg(not(windows))]
    {
        Arc::new(|| Err("Live audio is only available on Windows".into()))
    }
}
