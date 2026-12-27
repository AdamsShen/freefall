use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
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
    inner: Arc<Mutex<Inner>>,
}

impl OllamaLifecycle {
    pub fn new(_runtime: Option<PythonRuntime>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                owned: None,
                job: None,
                error: None,
            })),
        }
    }

    pub fn status(&self) -> LifecycleStatus {
        let (owned, busy, error) = {
            let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            (
                inner.owned.is_some(),
                inner.job.as_ref().map(|job| job.model.clone()),
                inner.error,
            )
        };
        let discovery = discover_ollama();
        LifecycleStatus {
            available: discovery.available,
            started_by_app: owned,
            running: discovery.available,
            busy,
            error,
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
                    let _ = previous.wait();
                }
                let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
                inner.owned = Some(child);
                inner.error = None;
                drop(inner);
                return Ok(self.status());
            }
            thread::sleep(Duration::from_millis(250));
        }
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();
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
        let executable = ollama_executable()
            .ok_or_else(|| "Ollama could not download a model: no trusted executable was found".to_string())?;
        let mut command = hidden_command(&executable);
        command
            .args(["pull", model])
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
        // Reserve the job under the same lock as spawning and publishing it:
        // two concurrent requests must never launch two downloads.
        let mut job_guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if job_guard.job.is_some() {
            return Err("an Ollama model download is already in progress".into());
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("could not start Ollama model pull: {error}"))?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Ollama model pull has no output".into());
        };
        let child = Arc::new(Mutex::new(child));
        let cancelled = Arc::new(AtomicBool::new(false));
        job_guard.job = Some(Job {
            model: model.to_string(),
            child: Arc::clone(&child),
            cancelled: Arc::clone(&cancelled),
        });
        job_guard.error = None;
        drop(job_guard);
        let inner = Arc::clone(&self.inner);
        let worker_child = Arc::clone(&child);
        let worker = thread::Builder::new()
            .name("freefall-ollama-pull".into())
            .spawn(move || {
                let outcome = monitor_pull(worker_child, stdout, cancelled, pull_timeout());
                let mut inner = inner.lock().unwrap_or_else(|error| error.into_inner());
                inner.job = None;
                inner.error = outcome.err();
            });
        if let Err(error) = worker {
            kill_and_reap(&child);
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            inner.job = None;
            inner.error = Some(LifecycleErrorKind::PullFailed);
            return Err(format!("could not monitor Ollama model pull: {error}"));
        }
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

fn monitor_pull(
    child: Arc<Mutex<Child>>,
    stdout: ChildStdout,
    cancelled: Arc<AtomicBool>,
    timeout: Duration,
) -> Result<(), LifecycleErrorKind> {
    let started = Instant::now();
    // Reading a pipe can block indefinitely even when the process produces no
    // output. Keep it separate from deadline/cancellation and never hold the
    // Child mutex while waiting for the process to exit.
    let (send, receive) = mpsc::channel();
    let reader = thread::Builder::new()
        .name("freefall-ollama-output".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                match (&mut reader)
                    .take((MAX_OUTPUT_LINE + 1) as u64)
                    .read_until(b'\n', &mut line)
                {
                    Ok(0) => {
                        let _ = send.send(true);
                        return;
                    }
                    Ok(_)
                        if line.len() <= MAX_OUTPUT_LINE
                            && !String::from_utf8_lossy(&line).to_ascii_lowercase().contains("error") => {}
                    _ => {
                        let _ = send.send(false);
                        return;
                    }
                }
            }
        });
    if reader.is_err() {
        kill_and_reap(&child);
        return Err(LifecycleErrorKind::PullFailed);
    }
    let mut output_ok = None;
    loop {
        let failure = if cancelled.load(Ordering::SeqCst) {
            Some(LifecycleErrorKind::Cancelled)
        } else if started.elapsed() >= timeout {
            Some(LifecycleErrorKind::Timeout)
        } else {
            if output_ok.is_none() {
                output_ok = match receive.try_recv() {
                    Ok(ok) => Some(ok),
                    Err(mpsc::TryRecvError::Disconnected) => Some(false),
                    Err(mpsc::TryRecvError::Empty) => None,
                };
            }
            let status = child.lock().unwrap_or_else(|error| error.into_inner()).try_wait();
            match status {
                Err(_) => Some(LifecycleErrorKind::PullFailed),
                Ok(_) if output_ok == Some(false) => Some(LifecycleErrorKind::PullFailed),
                Ok(Some(status)) if !status.success() => Some(LifecycleErrorKind::PullFailed),
                Ok(Some(_)) if output_ok == Some(true) => return Ok(()),
                _ => None,
            }
        };
        if let Some(error) = failure {
            kill_and_reap(&child);
            return Err(error);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn kill_and_reap(child: &Mutex<Child>) {
    let mut child = child.lock().unwrap_or_else(|error| error.into_inner());
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
        let _ = child.wait();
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
    let candidate = local.join("Programs").join("Ollama").join("ollama.exe");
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

    // Run a real, short-lived child without depending on Ollama, Python, or a
    // shell. This is never part of the default test run.
    #[test]
    #[ignore]
    fn pull_process_fixture() {
        if std::env::var("FREEFALL_OLLAMA_TEST_CHILD").as_deref() == Ok("error") {
            println!("error download failed");
        }
        thread::sleep(Duration::from_secs(2));
    }

    fn pull_child(mode: &str) -> (Arc<Mutex<Child>>, ChildStdout) {
        let mut child = hidden_command(&std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "ollama_lifecycle::tests::pull_process_fixture",
                "--nocapture",
            ])
            .env("FREEFALL_OLLAMA_TEST_CHILD", mode)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        (Arc::new(Mutex::new(child)), stdout)
    }

    #[test]
    fn a_silent_pull_times_out_and_reaps_the_real_child() {
        let (child, stdout) = pull_child("silent");
        let started = Instant::now();
        let outcome = monitor_pull(
            Arc::clone(&child),
            stdout,
            Arc::new(AtomicBool::new(false)),
            Duration::from_millis(100),
        );
        assert_eq!(outcome, Err(LifecycleErrorKind::Timeout));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(child.lock().unwrap().try_wait().unwrap().is_some());
    }

    #[test]
    fn an_error_line_does_not_wait_for_the_child_to_exit() {
        let (child, stdout) = pull_child("error");
        let started = Instant::now();
        let outcome = monitor_pull(
            Arc::clone(&child),
            stdout,
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(5),
        );
        assert_eq!(outcome, Err(LifecycleErrorKind::PullFailed));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(child.lock().unwrap().try_wait().unwrap().is_some());
    }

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
        if TcpStream::connect_timeout(&OLLAMA_ENDPOINT, CONNECT_TIMEOUT).is_err() && ollama_executable().is_none() {
            assert!(lifecycle.start().is_err());
        }
    }
}
