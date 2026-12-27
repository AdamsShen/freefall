use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::Serialize;

use crate::brain_service::{PythonRuntime, resolve_python};

pub const DEFAULT_MODEL: &str = "parakeet:v3";

const MODELS: &[LocalModelInfo] = &[
    LocalModelInfo {
        spec: "parakeet:v3",
        name: "Parakeet v3",
        size: "670 MB",
    },
    LocalModelInfo {
        spec: "canary:180m-flash",
        name: "Canary 180M Flash",
        size: "580 MB",
    },
    LocalModelInfo {
        spec: "whisper:small",
        name: "Whisper Small",
        size: "250 MB",
    },
    LocalModelInfo {
        spec: "whisper:turbo",
        name: "Whisper Turbo",
        size: "1.1 GB",
    },
];

struct LocalModelInfo {
    spec: &'static str,
    name: &'static str,
    size: &'static str,
}

pub fn is_known_model(spec: &str) -> bool {
    MODELS.iter().any(|model| model.spec == spec)
}

pub fn model_spec(spec: &str) -> Option<&'static str> {
    MODELS.iter().find(|model| model.spec == spec).map(|model| model.spec)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LocalModelState {
    Missing,
    Ready,
    Downloading { progress: f64 },
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSpeechModelStatus {
    pub spec: String,
    pub name: String,
    pub size: String,
    pub state: LocalModelState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalSpeechCapability {
    Ready,
    RuntimeMissing,
    PythonUnsupported,
    CheckFailed,
    NotChecked,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSpeechSnapshot {
    pub capability: LocalSpeechCapability,
    pub available: bool,
    pub working: Option<String>,
    pub models: Vec<LocalSpeechModelStatus>,
}

impl Default for LocalSpeechSnapshot {
    fn default() -> Self {
        Self {
            capability: LocalSpeechCapability::NotChecked,
            available: false,
            working: None,
            models: MODELS
                .iter()
                .map(|model| LocalSpeechModelStatus {
                    spec: model.spec.into(),
                    name: model.name.into(),
                    size: model.size.into(),
                    state: LocalModelState::Missing,
                })
                .collect(),
        }
    }
}

struct WorkingJob {
    spec: String,
    child: Arc<Mutex<Child>>,
    cancelled: Arc<AtomicBool>,
}

struct Inner {
    capability: LocalSpeechCapability,
    available: bool,
    states: BTreeMap<String, LocalModelState>,
    working: Option<WorkingJob>,
}

impl Inner {
    fn snapshot(&self) -> LocalSpeechSnapshot {
        LocalSpeechSnapshot {
            capability: self.capability,
            available: self.available,
            working: self.working.as_ref().map(|job| job.spec.clone()),
            models: MODELS
                .iter()
                .map(|model| LocalSpeechModelStatus {
                    spec: model.spec.into(),
                    name: model.name.into(),
                    size: model.size.into(),
                    state: self.states.get(model.spec).cloned().unwrap_or(LocalModelState::Missing),
                })
                .collect(),
        }
    }
}

pub struct LocalSpeechManager {
    runtime: Option<PythonRuntime>,
    inner: Arc<Mutex<Inner>>,
}

impl LocalSpeechManager {
    pub fn new() -> Self {
        let executable = std::env::current_exe().unwrap_or_default();
        let working_dir = std::env::current_dir().unwrap_or_default();
        let runtime = resolve_python(&executable, &working_dir);
        let manager = Self {
            runtime,
            inner: Arc::new(Mutex::new(Inner {
                capability: LocalSpeechCapability::NotChecked,
                available: false,
                states: BTreeMap::new(),
                working: None,
            })),
        };
        manager.refresh_status();
        manager
    }

    pub fn snapshot(&self) -> LocalSpeechSnapshot {
        self.inner.lock().unwrap_or_else(|error| error.into_inner()).snapshot()
    }

    pub fn refresh_status(&self) -> LocalSpeechSnapshot {
        let Some(runtime) = self.runtime.as_ref() else {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            inner.capability = LocalSpeechCapability::RuntimeMissing;
            inner.available = false;
            return inner.snapshot();
        };
        let output = speech_command(runtime, &["status"]).and_then(|mut command| {
            command
                .output()
                .map_err(|error| format!("could not check on-device speech models: {error}"))
        });
        let parsed = output
            .ok()
            .filter(|output| output.status.success())
            .map(|output| parse_status(&String::from_utf8_lossy(&output.stdout)));
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if inner.working.is_some() {
            return inner.snapshot();
        }
        match parsed {
            Some(parsed) => {
                inner.capability = parsed.capability;
                inner.available = parsed.capability == LocalSpeechCapability::Ready;
                if inner.available {
                    inner.states = parsed.states;
                }
            }
            None => {
                inner.capability = LocalSpeechCapability::CheckFailed;
                inner.available = false;
            }
        }
        inner.snapshot()
    }

    pub fn install(&self, spec: &str) -> Result<LocalSpeechSnapshot, String> {
        let spec = model_spec(spec).ok_or_else(|| "unknown on-device speech model".to_string())?;
        let Some(runtime) = self.runtime.clone() else {
            return Err("the bundled speech runtime is unavailable".into());
        };
        let mut child = speech_command(&runtime, &["install", spec])?
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("could not start the speech model download: {error}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "the speech model downloader has no output stream".to_string())?;
        let child = Arc::new(Mutex::new(child));
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if !inner.available {
            let _ = child.lock().unwrap_or_else(|error| error.into_inner()).kill();
            return Err("the on-device speech runtime is unavailable".into());
        }
        if let Some(working) = &inner.working {
            let _ = child.lock().unwrap_or_else(|error| error.into_inner()).kill();
            return Err(format!("{} is already downloading", working.spec));
        }
        if inner.states.get(spec) == Some(&LocalModelState::Ready) {
            let _ = child.lock().unwrap_or_else(|error| error.into_inner()).kill();
            return Ok(inner.snapshot());
        }
        inner
            .states
            .insert(spec.into(), LocalModelState::Downloading { progress: 0.0 });
        inner.working = Some(WorkingJob {
            spec: spec.into(),
            child: Arc::clone(&child),
            cancelled: Arc::clone(&cancelled),
        });
        let snapshot = inner.snapshot();
        drop(inner);

        let update = Arc::clone(&self.inner);
        let worker_runtime = runtime.clone();
        let worker_child = Arc::clone(&child);
        if let Err(error) = thread::Builder::new()
            .name("freefall-speech-download".into())
            .spawn(move || {
                let mut ready = false;
                let mut failure = None;
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    match parse_install_line(&line) {
                        InstallLine::Progress(progress) => {
                            if !cancelled.load(Ordering::SeqCst) {
                                let mut inner = update.lock().unwrap_or_else(|error| error.into_inner());
                                inner
                                    .states
                                    .insert(spec.into(), LocalModelState::Downloading { progress });
                            }
                        }
                        InstallLine::Ready => ready = true,
                        InstallLine::Failed(message) => failure = Some(message),
                        InstallLine::Ignore => {}
                    }
                }
                let status = worker_child.lock().unwrap_or_else(|error| error.into_inner()).wait();
                let was_cancelled = cancelled.load(Ordering::SeqCst);
                let final_state = if was_cancelled {
                    let _ = speech_command(&worker_runtime, &["remove", spec]);
                    LocalModelState::Missing
                } else if ready && status.is_ok_and(|status| status.success()) {
                    LocalModelState::Ready
                } else {
                    LocalModelState::Failed {
                        message: failure.unwrap_or_else(|| "The speech model could not be installed.".into()),
                    }
                };
                let mut inner = update.lock().unwrap_or_else(|error| error.into_inner());
                inner.states.insert(spec.into(), final_state);
                inner.working = None;
            })
        {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            inner.working = None;
            inner.states.insert(
                spec.into(),
                LocalModelState::Failed {
                    message: format!("could not monitor the speech model download: {error}"),
                },
            );
            let _ = child.lock().unwrap_or_else(|error| error.into_inner()).kill();
        }
        Ok(snapshot)
    }

    pub fn cancel(&self) -> LocalSpeechSnapshot {
        let job = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .working
            .as_ref()
            .map(|job| (Arc::clone(&job.child), Arc::clone(&job.cancelled), job.spec.clone()));
        if let Some((child, cancelled, _spec)) = job {
            cancelled.store(true, Ordering::SeqCst);
            let _ = child.lock().unwrap_or_else(|error| error.into_inner()).kill();
        }
        self.snapshot()
    }

    pub fn remove(&self, spec: &str) -> Result<LocalSpeechSnapshot, String> {
        let spec = model_spec(spec).ok_or_else(|| "unknown on-device speech model".to_string())?;
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| "the bundled speech runtime is unavailable".to_string())?;
        if self.snapshot().working.is_some() {
            return Err("finish or cancel the current speech model download first".into());
        }
        let output = speech_command(runtime, &["remove", spec])?
            .output()
            .map_err(|error| format!("could not remove the speech model: {error}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() || stdout.lines().last() != Some("missing") {
            return Err(stdout
                .lines()
                .find_map(|line| line.strip_prefix("error "))
                .unwrap_or("The speech model could not be removed.")
                .chars()
                .take(300)
                .collect());
        }
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.states.insert(spec.into(), LocalModelState::Missing);
        Ok(inner.snapshot())
    }
}

impl Default for LocalSpeechManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LocalSpeechManager {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn speech_command(runtime: &PythonRuntime, args: &[&str]) -> Result<Command, String> {
    let mut command = Command::new(&runtime.executable);
    command
        .args(["-B", "-m", "freefall.cli", "speech-model"])
        .args(args)
        .current_dir(&runtime.root)
        .stdin(Stdio::null());
    for inherited in std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_string_lossy().to_ascii_uppercase().ends_with("_API_KEY"))
    {
        command.env_remove(inherited);
    }
    hide_console(&mut command);
    Ok(command)
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

struct ParsedStatus {
    capability: LocalSpeechCapability,
    states: BTreeMap<String, LocalModelState>,
}

fn parse_status(stdout: &str) -> ParsedStatus {
    let mut capability = LocalSpeechCapability::Ready;
    let mut states = BTreeMap::new();
    for line in stdout.lines() {
        let parts: Vec<_> = line.split_whitespace().collect();
        match parts.as_slice() {
            ["unavailable"] => capability = LocalSpeechCapability::PythonUnsupported,
            ["needs-runtime"] => capability = LocalSpeechCapability::RuntimeMissing,
            [spec, state] if is_known_model(spec) => {
                states.insert(
                    (*spec).into(),
                    if *state == "ready" {
                        LocalModelState::Ready
                    } else {
                        LocalModelState::Missing
                    },
                );
            }
            _ => {}
        }
    }
    if capability != LocalSpeechCapability::Ready {
        states.clear();
    }
    ParsedStatus { capability, states }
}

enum InstallLine {
    Progress(f64),
    Ready,
    Failed(String),
    Ignore,
}

fn parse_install_line(line: &str) -> InstallLine {
    let line = line.trim();
    if line == "ready" {
        return InstallLine::Ready;
    }
    if let Some(value) = line.strip_prefix("progress ") {
        return match value.parse::<f64>() {
            Ok(progress) if progress.is_finite() => InstallLine::Progress(progress.clamp(0.0, 1.0)),
            _ => InstallLine::Ignore,
        };
    }
    if let Some(message) = line.strip_prefix("error ") {
        return InstallLine::Failed(message.chars().take(300).collect());
    }
    InstallLine::Ignore
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reports_installed_models_and_unavailable_runtimes_honestly() {
        let ready = parse_status("parakeet:v3 ready\ncanary:180m-flash missing\nwhisper:small ready\n");
        assert_eq!(ready.capability, LocalSpeechCapability::Ready);
        assert_eq!(ready.states["parakeet:v3"], LocalModelState::Ready);
        assert_eq!(ready.states["canary:180m-flash"], LocalModelState::Missing);

        let missing = parse_status("needs-runtime\nparakeet:v3 ready\n");
        assert_eq!(missing.capability, LocalSpeechCapability::RuntimeMissing);
        assert!(missing.states.is_empty());
        assert_eq!(
            parse_status("unavailable\n").capability,
            LocalSpeechCapability::PythonUnsupported
        );
    }

    #[test]
    fn install_output_is_bounded_and_progress_never_escapes_zero_to_one() {
        assert!(matches!(
            parse_install_line("progress -2"),
            InstallLine::Progress(value) if value == 0.0
        ));
        assert!(matches!(
            parse_install_line("progress 8"),
            InstallLine::Progress(value) if value == 1.0
        ));
        assert!(matches!(parse_install_line("ready"), InstallLine::Ready));
        assert!(matches!(
            parse_install_line(&format!("error {}", "x".repeat(500))),
            InstallLine::Failed(message) if message.len() == 300
        ));
        assert!(matches!(parse_install_line("progress NaN"), InstallLine::Ignore));
    }

    #[test]
    fn only_the_four_mac_models_can_be_installed_or_removed() {
        for spec in ["parakeet:v3", "canary:180m-flash", "whisper:small", "whisper:turbo"] {
            assert_eq!(model_spec(spec), Some(spec));
        }
        assert_eq!(model_spec("../other"), None);
        assert_eq!(model_spec("--help"), None);
    }

    #[test]
    fn snapshot_is_serializable_without_paths_or_credentials() {
        let snapshot = LocalSpeechSnapshot::default();
        let text = serde_json::to_string(&snapshot).unwrap();
        assert!(text.contains("\"capability\":\"notChecked\""));
        assert!(text.contains("\"spec\":\"parakeet:v3\""));
        assert!(!text.contains("API_KEY"));
        assert!(!text.contains("\\\\"));
    }
}
