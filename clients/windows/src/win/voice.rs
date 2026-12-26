//! Push to talk: the microphone opens only while asked, then Windows
//! recognizes a short phrase on this computer. No model key is used.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use windows::Win32::Media::Audio::{
    HWAVEIN, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, waveInClose, waveInOpen, waveInPrepareHeader,
    waveInReset, waveInStart, waveInUnprepareHeader,
};

static SPEAKING: Mutex<Option<std::process::Child>> = Mutex::new(None);

pub fn mic_mark(open: bool) {
    if std::env::var_os("FREEFALL_MIC_DUMP").is_some() {
        let _ = std::fs::write(
            std::env::temp_dir().join("freefall-mic.txt"),
            if open { "open" } else { "closed" },
        );
    }
}

pub fn record_ms(ms: u32) -> Result<Vec<u8>, String> {
    record_while(ms, || false)
}

pub fn record_while(max_ms: u32, mut stop: impl FnMut() -> bool) -> Result<Vec<u8>, String> {
    let rate = 24_000u32;
    let bytes = (rate * 2 * max_ms / 1000) as usize;
    let mut pcm = vec![0u8; bytes.max(2)];
    unsafe {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut handle = HWAVEIN::default();
        let opened = waveInOpen(
            Some(&mut handle),
            WAVE_MAPPER,
            &format,
            None,
            None,
            windows::Win32::Media::Audio::MIDI_WAVE_OPEN_TYPE(0),
        );
        if opened != 0 {
            return Err(format!("microphone: waveInOpen {opened}"));
        }
        let mut header = WAVEHDR {
            lpData: windows::core::PSTR(pcm.as_mut_ptr()),
            dwBufferLength: pcm.len() as u32,
            ..Default::default()
        };
        let prepared = waveInPrepareHeader(handle, &mut header, std::mem::size_of::<WAVEHDR>() as u32);
        if prepared != 0 {
            let _ = waveInClose(handle);
            return Err(format!("microphone: prepare {prepared}"));
        }
        let added =
            windows::Win32::Media::Audio::waveInAddBuffer(handle, &mut header, std::mem::size_of::<WAVEHDR>() as u32);
        if added != 0 {
            let _ = waveInUnprepareHeader(handle, &mut header, std::mem::size_of::<WAVEHDR>() as u32);
            let _ = waveInClose(handle);
            return Err(format!("microphone: buffer {added}"));
        }
        let _ = waveInStart(handle);
        mic_mark(true);
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_millis(max_ms as u64) && !stop() {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let _ = waveInReset(handle);
        let recorded = header.dwBytesRecorded as usize;
        let _ = waveInUnprepareHeader(handle, &mut header, std::mem::size_of::<WAVEHDR>() as u32);
        let _ = waveInClose(handle);
        mic_mark(false);
        pcm.truncate(recorded.min(pcm.len()));
    }
    if pcm.is_empty() {
        Err("microphone: no audio".into())
    } else {
        Ok(pcm)
    }
}

pub fn recognize(pcm: &[u8]) -> Result<String, String> {
    let wav = std::env::temp_dir().join("freefall-talk.wav");
    write_wav(&wav, pcm)?;
    let result = std::env::temp_dir().join("freefall-talk.txt");
    let _ = std::fs::remove_file(&result);
    let script = format!(
        "Add-Type -AssemblyName System.Speech; $installed = [System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers(); $culture = if ($installed | Where-Object {{ $_.Culture.Name -eq 'en-US' }}) {{ 'en-US' }} else {{ $installed[0].Culture.Name }}; $e = New-Object System.Speech.Recognition.SpeechRecognitionEngine ([cultureinfo]$culture); $c = New-Object System.Speech.Recognition.Choices; foreach ($phrase in @('scroll down','scroll up','page down','page up','向下滚动','向上滚动')) {{ [void]$c.Add($phrase) }}; $b = New-Object System.Speech.Recognition.GrammarBuilder; $b.Culture = $e.RecognizerInfo.Culture; $b.Append($c); $e.LoadGrammar((New-Object System.Speech.Recognition.Grammar $b)); $e.SetInputToWaveFile('{}'); $r = $e.Recognize(); $text = if ($r) {{ $r.Text }} else {{ '' }}; [IO.File]::WriteAllText('{}', $text, [Text.UTF8Encoding]::new($false))",
        wav.display(),
        result.display()
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("speech: {e}"))?;
    let text = std::fs::read_to_string(&result).unwrap_or_default().trim().to_string();
    if text.is_empty() && !output.status.success() {
        return Err(format!("speech: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let text = match text.as_str() {
        "向下滚动" => "scroll down".into(),
        "向上滚动" => "scroll up".into(),
        _ => text,
    };
    if text.is_empty() {
        Err("speech: nothing recognized".into())
    } else {
        Ok(text)
    }
}

pub fn speak(text: &str) -> Result<(), String> {
    stop_speaking();
    let mut child = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Speak([Console]::In.ReadToEnd())",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("speak: {e}"))?;
    if let Some(stdin) = child.stdin.as_mut() {
        stdin.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    if let Ok(mut slot) = SPEAKING.lock() {
        *slot = Some(child);
    }
    Ok(())
}

pub fn stop_speaking() {
    if let Ok(mut slot) = SPEAKING.lock()
        && let Some(mut child) = slot.take()
    {
        let _ = child.kill();
        let _ = child.wait();
        if std::env::var_os("FREEFALL_MIC_DUMP").is_some() {
            let _ = std::fs::write(std::env::temp_dir().join("freefall-voice-stop.txt"), "stopped");
        }
    }
}

pub fn speaking() -> bool {
    let Ok(mut slot) = SPEAKING.lock() else { return false };
    let Some(child) = slot.as_mut() else { return false };
    match child.try_wait() {
        Ok(None) => true,
        _ => {
            *slot = None;
            false
        }
    }
}

pub fn play_pcm(pcm: &[u8]) -> Result<(), String> {
    let wav = std::env::temp_dir().join("freefall-live.wav");
    write_wav(&wav, pcm)?;
    stop_speaking();
    let child = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(New-Object System.Media.SoundPlayer '{}').PlaySync()", wav.display()),
        ])
        .spawn()
        .map_err(|e| format!("play: {e}"))?;
    if let Ok(mut slot) = SPEAKING.lock() {
        *slot = Some(child);
    }
    if std::env::var_os("FREEFALL_MIC_DUMP").is_some() {
        let _ = std::fs::write(std::env::temp_dir().join("freefall-voice.txt"), pcm.len().to_string());
    }
    Ok(())
}

pub fn local_note() -> String {
    "On-device model speech is not in this install. Windows phrase recognition is used for short commands. The installer Python is 3.13, which can run local speech only after the local-stt runtime and a model are installed.".into()
}

fn write_wav(path: &std::path::Path, pcm: &[u8]) -> Result<(), String> {
    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let data_len = pcm.len() as u32;
    let riff_len = 36 + data_len;
    file.write_all(b"RIFF").map_err(|e| e.to_string())?;
    file.write_all(&riff_len.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(b"WAVEfmt ").map_err(|e| e.to_string())?;
    file.write_all(&16u32.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&1u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&1u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&24_000u32.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&48_000u32.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&2u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&16u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(b"data").map_err(|e| e.to_string())?;
    file.write_all(&data_len.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(pcm).map_err(|e| e.to_string())?;
    Ok(())
}
