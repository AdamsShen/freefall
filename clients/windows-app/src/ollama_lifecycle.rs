use std::fs;
use std::io::{BufRead, BufReader};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::brain_service::PythonRuntime;
use crate::model_readiness::{OllamaDiscovery, discover_ollama};

const OLLAMA_ENDPOINT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 11434);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_MODEL_NAME: usize = 128;
const MAX_OUTPUT_LINE: usize = 512;

pub fn start_timeout() -> Duration {
    Duration::from_secs(20)
}

pub fn pull_timeout() -> Duration {
    Duration::from_secs(900)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleErrorKind {
    InvalidModel,
    UntrustedExecutable,
    MissingRuntime,
    StartFailed,
    Timeout,
    Cancelled,
    PullFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleStatus {
    pub available: bool,
    pub started_by_app: bool,
    pub running: bool,
    pub busy: Option<String>,
    pub error: Option<LifecycleErrorKind>,
    pub discovery: OllamaDiscovery,
}

struct Job {
    model: String,
    child: Arc<Mutex<Child>>,
    cancelled: Arc<AtomicBool>,
}

struct Inner {
    owned: Option<Child>,
    job: Option<Job>,
    error: Option<LifecycleErrorKind>,
}

pub struct OllamaLifecycle {
    runtime: Option<PythonRuntime>,
    inner: Arc<Mutex<Inner>>,
}

impl OllamaLifecycle {
    pub fn new(runtime: Option<PythonRuntime>) -> Self {
        Self {
            runtime,
            inner: Arc::new(Mutex::new(Inner {
                owned: None,
                job: None,
                error: None,
            })),
        }
    }

    pub fn status(&self) -> LifecycleStatus {
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let discovery = discover_ollama();
        let owned = inner.owned.is_some();
        LifecycleStatus {
            available: discovery.available,
            started_by_app: owned,
            running: discovery.available,
            busy: inner.job.as_ref().map(|job| job.model.clone()),
            error: inner.error,
            discovery,
        }
    }

    pub fn start(&self) -> Result<LifecycleStatus, String> {
        if discover_ollama().available {
            return Ok(self.status());
        }
        let executable = ollama_executable()
            .ok_or_else(|| "Ollama could not be started: no trusted executable was found".to_string())?;
        let child = hidden_command(&executable)
            .arg("serve")
            .env_remove("HTTP_PROXY")
            .env_remove("HTTPS_PROXY")
            .env_remove("ALL_PROXY")
            .env("OLLAMA_HOST", "127.0.0.1:11434")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("could not start Ollama: {error}"))?;
        let started = Instant::now();
        while started.elapsed() < start_timeout() {
            if discover_ollama().available {
                let previous = self
                    .inner
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .owned
                    .take();
                if let Some(mut previous) = previous
                    && let Ok(None) = previous.try_wait()
                {
                    let _ = previous.kill();
                }
                let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
                inner.owned = Some(child);
                inner.error = None;
                return Ok(self.status());
            }
            thread::sleep(Duration::from_millis(250));
        }
        let mut child = child;
        let _ = child.kill();
        self.set_error(LifecycleErrorKind::Timeout);
        Err("Ollama did not become ready on 127.0.0.1:11434 in time".into())
    }

    pub fn pull_vision(&self, model: &str) -> Result<LifecycleStatus, String> {
        let model = validated_model(model).ok_or_else(|| "invalid Ollama vision model name".to_string())?;
        if !discover_ollama().available {
            self.start()?;
        }
        let existing = discover_ollama();
        if existing.vision_models.iter().any(|name| name == model) {
            return Ok(self.status());
        }
        {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if inner.job.is_some() {
                return Err("an Ollama model download is already in progress".into());
            }
        }
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| "the bundled Python runtime is unavailable".to_string())?;
        let mut command = hidden_command(&runtime.executable);
        command
            .args(["-B", "-m", "freefall.cli", "ollama-model", "pull", model])
            .current_dir(&runtime.root)
            .env_remove("HTTP_PROXY")
            .env_remove("HTTPS_PROXY")
            .env_remove("ALL_PROXY")
            .env("OLLAMA_HOST", "127.0.0.1:11434")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (name, _) in std::env::vars()
            .filter(|(name, _)| name.ends_with("_API_KEY") || name.contains("TOKEN") || name.contains("SECRET"))
        {
            command.env_remove(name);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("could not start Ollama model pull: {error}"))?;
        let stdout = child.stdout.take().ok_or_else(|| "Ollama model pull has no output".to_string())?;
        let child = Arc::new(Mutex::new(child));
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            inner.job = Some(Job {
                model: model.to_string(),
                child: Arc::clone(&child),
                cancelled: Arc::clone(&cancelled),
            });
            inner.error = None;
        }
        let inner = Arc::clone(&self.inner);
        let worker_model = model.to_string();
        let started = Instant::now();
        thread::Builder::new()
            .name("freefall-ollama-pull".into())
            .spawn(move || {
                let mut outcome = Ok(());
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else {
                        outcome = Err(());
                        break;
                    };
                    if line.len() > MAX_OUTPUT_LINE || line.to_ascii_lowercase().contains("error") {
                        outcome = Err(());
                        break;
                    }
                    if cancelled.load(Ordering::SeqCst) || started.elapsed() > pull_timeout() {
                        outcome = Err(());
                        break;
                    }
                }
                let status = child
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .wait();
                let was_cancelled = cancelled.load(Ordering::SeqCst);
                let mut inner = inner.lock().unwrap_or_else(|error| error.into_inner());
                inner.job = None;
                inner.error = if was_cancelled {
                    Some(LifecycleErrorKind::Cancelled)
                } else if outcome.is_err() || !status.is_ok_and(|status| status.success()) {
                    Some(LifecycleErrorKind::PullFailed)
                } else {
                    None
                };
                let _ = worker_model;
            })
            .map_err(|error| format!("could not monitor Ollama model pull: {error}"))?;
        Ok(self.status())
    }

    pub fn cancel(&self) -> LifecycleStatus {
        let job = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .job
            .as_ref()
            .map(|job| (Arc::clone(&job.child), Arc::clone(&job.cancelled)));
        if let Some((child, cancelled)) = job {
            cancelled.store(true, Ordering::SeqCst);
            let _ = child.lock().unwrap_or_else(|error| error.into_inner()).kill();
        }
        self.status()
    }

    pub fn stop(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(mut child) = inner.owned.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn set_error(&self, error: LifecycleErrorKind) {
        self.inner.lock().unwrap_or_else(|error| error.into_inner()).error = Some(error);
    }
}

impl Drop for OllamaLifecycle {
    fn drop(&mut self) {
        self.cancel();
        self.stop();
    }
}

pub fn validated_model(model: &str) -> Option<&str> {
    let model = model.trim();
    if model.is_empty() || model.len() > MAX_MODEL_NAME || model.chars().any(char::is_control) {
        return None;
    }
    if !model
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ':' | '.' | '-' | '_'))
    {
        return None;
    }
    Some(model)
}

fn ollama_executable() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let candidate = local
        .join("Programs")
        .join("Ollama")
        .join("ollama.exe");
    let canonical = fs::canonicalize(&candidate).ok()?;
    trusted_ollama_executable(&canonical).then_some(canonical)
}

fn trusted_ollama_executable(path: &Path) -> bool {
    let Some(parent) = path.parent() else { return false };
    let Some(expected_root) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return false;
    };
    let Ok(expected_root) = fs::canonicalize(expected_root.join("Programs").join("Ollama")) else {
        return false;
    };
    parent == expected_root && path.is_file() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

fn hidden_command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;

    #[test]
    fn model_names_are_bounded_and_path_safe() {
        assert_eq!(validated_model("qwen3-vl:4b-instruct"), Some("qwen3-vl:4b-instruct"));
        assert_eq!(validated_model("qwen3-vl:4b\r\n--evil"), None);
        assert_eq!(validated_model("../ollama"), None);
        assert_eq!(validated_model(""), None);
    }

    #[test]
    fn default_status_is_safe_when_runtime_missing() {
        let lifecycle = OllamaLifecycle::new(None);
        let status = lifecycle.status();
        assert!(!status.started_by_app);
        assert!(status.busy.is_none());
    }

    #[test]
    fn start_refuses_when_no_trusted_executable_exists() {
        let lifecycle = OllamaLifecycle::new(None);
        if TcpStream::connect_timeout(&OLLAMA_ENDPOINT, CONNECT_TIMEOUT).is_err()
            && ollama_executable().is_none()
        {
            assert!(lifecycle.start().is_err());
        }
    }
}
