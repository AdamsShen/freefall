//! Lifecycle for the local Python brain.
//!
//! The Windows app starts this process itself, waits until it identifies as a
//! Freefall brain, and stops only the process it owns. Extra environment
//! values (API keys) are passed only to that owned child, never to a brain
//! that was already running and never written to the log.

use std::collections::VecDeque;
use std::collections::hash_map::DefaultHasher;
use std::fs::{File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use freefall_client_core::owner::{self, Listener, Place};
use freefall_client_core::transport;
use serde::Serialize;

pub const DEFAULT_START_TIMEOUT: Duration = Duration::from_secs(25);
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_millis(700);
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(150);
pub const DEFAULT_STOP_GRACE: Duration = Duration::from_millis(1200);
const KEEP_OUTPUT_LINES: usize = 200;
const ERROR_OUTPUT_LINES: usize = 20;
const READER_DRAIN_GRACE: Duration = Duration::from_millis(300);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub struct BrainLaunchOptions {
    pub start_timeout: Duration,
    pub probe_timeout: Duration,
    pub poll_interval: Duration,
    pub stop_grace: Duration,
    pub log_path: PathBuf,
    /// Test or deployment override. Normal discovery checks the bundled
    /// runtime first and then the repository virtual environment.
    pub python_override: Option<PathBuf>,
    pub current_exe: Option<PathBuf>,
    pub working_dir: Option<PathBuf>,
}

impl Default for BrainLaunchOptions {
    fn default() -> Self {
        Self {
            start_timeout: DEFAULT_START_TIMEOUT,
            probe_timeout: DEFAULT_PROBE_TIMEOUT,
            poll_interval: DEFAULT_POLL_INTERVAL,
            stop_grace: DEFAULT_STOP_GRACE,
            log_path: std::env::temp_dir().join("freefall-brain.log"),
            python_override: None,
            current_exe: None,
            working_dir: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct EnsuredBrain {
    pub url: String,
    /// Present only when this app started the brain. The session sends a
    /// proof derived from it; the token itself never travels over the socket.
    pub owner_token: Option<String>,
    pub started_by_app: bool,
    pub moved: Option<String>,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BrainRuntimeState {
    Managed,
    Reused,
    Starting,
    Stopped,
    Conflict,
    External,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainRuntimeStatus {
    pub state: BrainRuntimeState,
    pub running: Option<bool>,
    pub can_restart: bool,
}

impl BrainRuntimeStatus {
    fn running(state: BrainRuntimeState, can_restart: bool) -> Self {
        Self {
            state,
            running: Some(true),
            can_restart,
        }
    }

    fn not_running(state: BrainRuntimeState) -> Self {
        Self {
            state,
            running: Some(false),
            can_restart: false,
        }
    }

    fn external() -> Self {
        Self {
            state: BrainRuntimeState::External,
            running: None,
            can_restart: false,
        }
    }
}

impl std::fmt::Debug for EnsuredBrain {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EnsuredBrain")
            .field("url", &self.url)
            .field("owner_token", &self.owner_token.as_ref().map(|_| "[redacted]"))
            .field("started_by_app", &self.started_by_app)
            .field("moved", &self.moved)
            .field("generation", &self.generation)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonRuntime {
    pub executable: PathBuf,
    pub root: PathBuf,
    pub bundled: bool,
}

/// The local WebSocket endpoint a URL names, with `localhost` normalised to
/// IPv4 so it reaches the brain's default `127.0.0.1` listener. Remote URLs
/// and malformed URLs return None and are never auto-started.
pub fn local_endpoint(url: &str) -> Option<SocketAddr> {
    let mut addr = transport::loopback_addr(url).ok()?;
    let authority = url.strip_prefix("ws://")?.split('/').next().unwrap_or_default();
    if authority.eq_ignore_ascii_case("localhost")
        || authority
            .get(..10)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("localhost:"))
    {
        addr.set_ip(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    Some(addr)
}

pub fn resolve_python(current_exe: &Path, working_dir: &Path) -> Option<PythonRuntime> {
    bundled_python(current_exe)
        .or_else(|| repo_python(current_exe))
        .or_else(|| repo_python(working_dir))
}

fn bundled_python(exe: &Path) -> Option<PythonRuntime> {
    let install = exe.parent()?.parent()?;
    let python = install.join("brain").join("python").join(python_executable_name());
    python.is_file().then(|| PythonRuntime {
        executable: python,
        root: install.to_path_buf(),
        bundled: true,
    })
}

fn repo_python(start: &Path) -> Option<PythonRuntime> {
    for directory in start.ancestors() {
        if !directory.join("pyproject.toml").is_file() {
            continue;
        }
        let python = directory
            .join(".venv")
            .join(venv_bin_dir())
            .join(python_executable_name());
        if python.is_file() {
            return Some(PythonRuntime {
                executable: python,
                root: directory.to_path_buf(),
                bundled: false,
            });
        }
    }
    None
}

#[cfg(windows)]
fn python_executable_name() -> &'static str {
    "python.exe"
}

#[cfg(not(windows))]
fn python_executable_name() -> &'static str {
    "python"
}

#[cfg(windows)]
fn venv_bin_dir() -> &'static str {
    "Scripts"
}

#[cfg(not(windows))]
fn venv_bin_dir() -> &'static str {
    "bin"
}

pub struct BrainManager {
    options: BrainLaunchOptions,
    gate: Mutex<()>,
    state: Mutex<ManagerState>,
    shutdown: AtomicBool,
}

struct ManagerState {
    process: Option<Arc<Mutex<StartedBrain>>>,
    requested_url: Option<String>,
    actual_url: Option<String>,
    owner_token: Option<String>,
    env_fingerprint: Option<u64>,
    moved: Option<String>,
    generation: u64,
}

impl BrainManager {
    pub fn new(options: BrainLaunchOptions) -> Self {
        Self {
            options,
            gate: Mutex::new(()),
            state: Mutex::new(ManagerState {
                process: None,
                requested_url: None,
                actual_url: None,
                owner_token: None,
                env_fingerprint: None,
                moved: None,
                generation: 0,
            }),
            shutdown: AtomicBool::new(false),
        }
    }

    /// Make sure a local brain is reachable. Remote URLs are returned
    /// unchanged, but no process is started and extra environment is ignored.
    pub fn ensure(&self, requested_url: &str) -> Result<EnsuredBrain, String> {
        self.ensure_with_env(requested_url, &[])
    }

    /// [extra_env] is used only if this call starts the brain itself. It is
    /// never applied to an already-running external brain. Secret values are
    /// kept out of logs, errors and persisted state.
    pub fn ensure_with_env(&self, requested_url: &str, extra_env: &[(String, String)]) -> Result<EnsuredBrain, String> {
        let _gate = lock(&self.gate)?;
        self.ensure_locked(requested_url, extra_env)
    }

    /// Stop the brain this manager owns and start it again so new credentials
    /// take effect. An external brain is left untouched.
    pub fn restart(&self, requested_url: &str, extra_env: &[(String, String)]) -> Result<EnsuredBrain, String> {
        let _gate = lock(&self.gate)?;
        self.stop_current();
        self.ensure_locked(requested_url, extra_env)
    }

    /// Permanently stop this manager's owned child. Safe to call on app exit
    /// and safe to repeat. A subsequent ensure is refused.
    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let process = {
            let mut state = lock_unpoisoned(&self.state);
            let process = state.process.take();
            let had_process = process.is_some();
            state.requested_url = None;
            state.actual_url = None;
            state.owner_token = None;
            state.env_fingerprint = None;
            state.moved = None;
            if had_process {
                state.generation = state.generation.wrapping_add(1);
            }
            process
        };
        if let Some(process) = process {
            stop_process(&process);
        }
    }

    pub fn generation(&self) -> u64 {
        lock_unpoisoned(&self.state).generation
    }

    /// Describe the brain without changing it or exposing process details.
    /// Only a child started and still managed by this app may be restarted.
    pub fn runtime_status(&self, requested_url: &str) -> BrainRuntimeStatus {
        let owned = {
            let state = lock_unpoisoned(&self.state);
            state
                .process
                .as_ref()
                .map(|process| (process.clone(), state.actual_url.clone()))
        };
        if let Some((process, actual_url)) = owned {
            let mut brain = lock_unpoisoned(&process);
            if !brain.stopped {
                if actual_url.is_none() {
                    return BrainRuntimeStatus::not_running(BrainRuntimeState::Starting);
                }
                if brain.running_and_ready(self.options.probe_timeout) {
                    return BrainRuntimeStatus::running(BrainRuntimeState::Managed, true);
                }
            }
        }

        let Some(addr) = local_endpoint(requested_url) else {
            return BrainRuntimeStatus::external();
        };
        classify_unowned_listener(owner::listener(addr, self.options.probe_timeout))
    }

    fn ensure_locked(&self, requested_url: &str, extra_env: &[(String, String)]) -> Result<EnsuredBrain, String> {
        if self.shutdown.load(Ordering::SeqCst) {
            return Err("the Freefall brain service has been stopped".into());
        }
        validate_extra_env(extra_env)?;

        let Some(asked) = local_endpoint(requested_url) else {
            return Ok(EnsuredBrain {
                url: requested_url.to_string(),
                owner_token: None,
                started_by_app: false,
                moved: None,
                generation: self.generation(),
            });
        };

        let fingerprint = environment_fingerprint(requested_url, extra_env);
        if let Some(cached) = self.cached_owned(requested_url, fingerprint)? {
            return Ok(cached);
        }

        let place = owner::place(asked, &|addr| owner::listener(addr, self.options.probe_timeout))?;
        let (addr, moved) = match place {
            Place::Use(addr) => {
                return Ok(EnsuredBrain {
                    url: owner::url(addr),
                    owner_token: None,
                    started_by_app: false,
                    moved: None,
                    generation: self.generation(),
                });
            }
            Place::Start { addr, moved } => (addr, moved),
        };

        let runtime = self.runtime()?;
        let token = owner::random_hex()?;
        let command = brain_command(&runtime, addr, &token, extra_env)?;
        let secrets: Vec<String> = std::iter::once(token.as_str())
            .chain(extra_env.iter().map(|(_, value)| value.as_str()))
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect();
        let process = Arc::new(Mutex::new(StartedBrain::spawn(
            command,
            addr,
            &self.options.log_path,
            &secrets,
            self.options.stop_grace,
        )?));
        self.install_process(process.clone())?;

        let ready = wait_for_ready(
            &process,
            self.options.start_timeout,
            self.options.probe_timeout,
            self.options.poll_interval,
        );
        if let Err(error) = ready {
            self.discard_process(&process);
            return Err(error);
        }
        if self.shutdown.load(Ordering::SeqCst) {
            self.discard_process(&process);
            return Err("the Freefall brain service has been stopped".into());
        }

        let actual_url = owner::url(addr);
        let generation = {
            let mut state = lock(&self.state)?;
            if !state
                .process
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &process))
            {
                drop(state);
                self.discard_process(&process);
                return Err("the Freefall brain was stopped while starting".into());
            }
            state.requested_url = Some(requested_url.to_string());
            state.actual_url = Some(actual_url.clone());
            state.owner_token = Some(token.clone());
            state.env_fingerprint = Some(fingerprint);
            state.moved = moved.clone();
            state.generation = state.generation.wrapping_add(1);
            state.generation
        };
        Ok(EnsuredBrain {
            url: actual_url,
            owner_token: Some(token),
            started_by_app: true,
            moved,
            generation,
        })
    }

    fn cached_owned(&self, requested_url: &str, fingerprint: u64) -> Result<Option<EnsuredBrain>, String> {
        let cached = {
            let state = lock(&self.state)?;
            state.process.clone().map(|process| {
                (
                    process,
                    state.requested_url.clone(),
                    state.actual_url.clone(),
                    state.owner_token.clone(),
                    state.env_fingerprint,
                    state.moved.clone(),
                    state.generation,
                )
            })
        };
        let Some((process, old_url, actual_url, token, old_fingerprint, moved, generation)) = cached else {
            return Ok(None);
        };
        let same_request = old_url.as_deref() == Some(requested_url) && old_fingerprint == Some(fingerprint);
        if same_request {
            let running = {
                let mut brain = lock(&process)?;
                brain.running_and_ready(self.options.probe_timeout)
            };
            if running {
                return Ok(Some(EnsuredBrain {
                    url: actual_url.expect("owned brain has an actual URL"),
                    owner_token: token,
                    started_by_app: true,
                    moved,
                    generation,
                }));
            }
        }
        self.remove_process(&process);
        Ok(None)
    }

    fn install_process(&self, process: Arc<Mutex<StartedBrain>>) -> Result<(), String> {
        let mut state = lock(&self.state)?;
        if self.shutdown.load(Ordering::SeqCst) {
            return Err("the Freefall brain service has been stopped".into());
        }
        state.process = Some(process);
        state.requested_url = None;
        state.actual_url = None;
        state.owner_token = None;
        state.env_fingerprint = None;
        state.moved = None;
        Ok(())
    }

    fn remove_process(&self, process: &Arc<Mutex<StartedBrain>>) {
        let removed = {
            let mut state = lock_unpoisoned(&self.state);
            if state
                .process
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, process))
            {
                state.process.take();
                state.requested_url = None;
                state.actual_url = None;
                state.owner_token = None;
                state.env_fingerprint = None;
                state.moved = None;
                state.generation = state.generation.wrapping_add(1);
                true
            } else {
                false
            }
        };
        if removed {
            stop_process(process);
        }
    }

    fn discard_process(&self, process: &Arc<Mutex<StartedBrain>>) {
        let owned = {
            let mut state = lock_unpoisoned(&self.state);
            if state
                .process
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, process))
            {
                state.process.take();
                state.requested_url = None;
                state.actual_url = None;
                state.owner_token = None;
                state.env_fingerprint = None;
                state.moved = None;
                true
            } else {
                false
            }
        };
        if owned {
            stop_process(process);
        }
    }

    fn stop_current(&self) {
        let process = {
            let mut state = lock_unpoisoned(&self.state);
            let process = state.process.take();
            state.requested_url = None;
            state.actual_url = None;
            state.owner_token = None;
            state.env_fingerprint = None;
            state.moved = None;
            if process.is_some() {
                state.generation = state.generation.wrapping_add(1);
            }
            process
        };
        if let Some(process) = process {
            stop_process(&process);
        }
    }

    fn runtime(&self) -> Result<PythonRuntime, String> {
        if let Some(python) = &self.options.python_override {
            if !python.is_file() {
                return Err(format!("Freefall brain Python is missing: {}", python.display()));
            }
            let cwd = self.working_dir();
            let root = repo_root_for(&cwd).or_else(|| repo_root_for(&self.current_exe()));
            return Ok(PythonRuntime {
                executable: python.clone(),
                root: root.unwrap_or(cwd),
                bundled: false,
            });
        }
        resolve_python(&self.current_exe(), &self.working_dir()).ok_or_else(|| {
            "Freefall could not find its brain. Start from the Freefall repository or reinstall the app.".into()
        })
    }

    fn current_exe(&self) -> PathBuf {
        self.options
            .current_exe
            .clone()
            .or_else(|| std::env::current_exe().ok())
            .unwrap_or_default()
    }

    fn working_dir(&self) -> PathBuf {
        self.options
            .working_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default()
    }
}

fn classify_unowned_listener(listener: Listener) -> BrainRuntimeStatus {
    match listener {
        Listener::Freefall => BrainRuntimeStatus::running(BrainRuntimeState::Reused, false),
        Listener::Nothing => BrainRuntimeStatus::not_running(BrainRuntimeState::Stopped),
        Listener::Other => BrainRuntimeStatus::not_running(BrainRuntimeState::Conflict),
    }
}

impl Drop for BrainManager {
    fn drop(&mut self) {
        self.stop();
    }
}

fn repo_root_for(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|directory| directory.join("pyproject.toml").is_file())
        .map(Path::to_path_buf)
}

fn brain_command(
    runtime: &PythonRuntime,
    addr: SocketAddr,
    owner_token: &str,
    extra_env: &[(String, String)],
) -> Result<Command, String> {
    let app_provider = extra_env
        .iter()
        .find(|(key, _)| key == crate::model_settings::BRAIN_PROVIDER_ENV)
        .map(|(_, value)| value.as_str());
    let mut command = Command::new(&runtime.executable);
    command.args([
        "-m",
        "freefall.cli",
        "serve",
        "--host",
        &addr.ip().to_string(),
        "--port",
        &addr.port().to_string(),
        "--only-named-hosted",
    ]);
    if let Some(provider) = app_provider {
        command.args(["--app-provider", provider]);
    }
    command
        .current_dir(&runtime.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for inherited in std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| should_scrub_inherited_key(&name.to_string_lossy()))
    {
        command.env_remove(inherited);
    }
    for (key, value) in extra_env {
        if key != crate::model_settings::BRAIN_PROVIDER_ENV {
            command.env(key, value);
        }
    }
    command
        .env("FREEFALL_EXIT_WITH_APP", "1")
        .env("PYTHONUNBUFFERED", "1")
        .env(owner::TOKEN_ENV, owner_token);
    hide_console(&mut command);
    Ok(command)
}

fn should_scrub_inherited_key(name: &str) -> bool {
    name.to_ascii_uppercase().ends_with("_API_KEY")
}

fn validate_extra_env(extra_env: &[(String, String)]) -> Result<(), String> {
    for (key, value) in extra_env {
        if key.is_empty() || key.contains(['=', '\0']) {
            return Err("brain environment variable name is invalid".into());
        }
        if value.contains('\0') {
            return Err(format!("brain environment value for {key} is invalid"));
        }
        if key.eq_ignore_ascii_case(owner::TOKEN_ENV)
            || key.eq_ignore_ascii_case("FREEFALL_EXIT_WITH_APP")
            || key.eq_ignore_ascii_case("PYTHONUNBUFFERED")
        {
            return Err(format!("brain environment variable {key} is reserved"));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

fn environment_fingerprint(requested_url: &str, extra_env: &[(String, String)]) -> u64 {
    let mut pairs: Vec<&(String, String)> = extra_env.iter().collect();
    pairs.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    let mut hasher = DefaultHasher::new();
    requested_url.hash(&mut hasher);
    pairs.len().hash(&mut hasher);
    for (key, value) in pairs {
        key.hash(&mut hasher);
        value.hash(&mut hasher);
    }
    hasher.finish()
}

struct Redactor {
    secrets: Vec<String>,
}

impl Redactor {
    fn new(values: &[String]) -> Self {
        let mut secrets: Vec<String> = values.iter().filter(|value| !value.is_empty()).cloned().collect();
        secrets.sort_by(|left, right| right.len().cmp(&left.len()).then(left.cmp(right)));
        secrets.dedup();
        Self { secrets }
    }

    fn redact(&self, text: &str) -> String {
        let mut output = text.to_string();
        for secret in &self.secrets {
            if output.contains(secret) {
                output = output.replace(secret, "[redacted]");
            }
        }
        output
    }
}

struct BrainLog {
    file: Option<File>,
    tail: VecDeque<String>,
    redactor: Redactor,
}

impl BrainLog {
    fn open(path: &Path, secrets: &[String]) -> Self {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = OpenOptions::new().create(true).append(true).open(path).ok();
        Self {
            file,
            tail: VecDeque::new(),
            redactor: Redactor::new(secrets),
        }
    }

    fn push(&mut self, line: &str) {
        let clean = self.redactor.redact(line.trim_end_matches(['\r', '\n']));
        if let Some(file) = self.file.as_mut() {
            let _ = writeln!(file, "{clean}");
        }
        self.tail.push_back(clean);
        while self.tail.len() > KEEP_OUTPUT_LINES {
            self.tail.pop_front();
        }
    }

    fn tail(&self) -> String {
        let start = self.tail.len().saturating_sub(ERROR_OUTPUT_LINES);
        self.tail.iter().skip(start).cloned().collect::<Vec<_>>().join("\n")
    }
}

struct StartedBrain {
    child: Child,
    addr: SocketAddr,
    log: Arc<Mutex<BrainLog>>,
    readers: Vec<JoinHandle<()>>,
    stop_grace: Duration,
    stopped: bool,
}

impl StartedBrain {
    fn spawn(
        mut command: Command,
        addr: SocketAddr,
        log_path: &Path,
        secrets: &[String],
        stop_grace: Duration,
    ) -> Result<Self, String> {
        let mut child = command.spawn().map_err(|error| {
            format!(
                "could not start the Freefall brain ({}): {error}",
                command.get_program().to_string_lossy()
            )
        })?;
        let log = Arc::new(Mutex::new(BrainLog::open(log_path, secrets)));
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(spawn_reader(stdout, log.clone()));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(spawn_reader(stderr, log.clone()));
        }
        Ok(Self {
            child,
            addr,
            log,
            readers,
            stop_grace,
            stopped: false,
        })
    }

    fn running_and_ready(&mut self, probe_timeout: Duration) -> bool {
        if self.stopped {
            return false;
        }
        match self.child.try_wait() {
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => return false,
        }
        owner::listener(self.addr, probe_timeout) == Listener::Freefall
    }

    fn output_tail(&self) -> String {
        lock_unpoisoned(&self.log).tail()
    }

    fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        drop(self.child.stdin.take());
        let deadline = Instant::now() + self.stop_grace;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(40));
                }
                Ok(None) | Err(_) => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }
        let reader_deadline = Instant::now() + READER_DRAIN_GRACE;
        while self.readers.iter().any(|reader| !reader.is_finished()) && Instant::now() < reader_deadline {
            thread::sleep(Duration::from_millis(10));
        }
        for reader in self.readers.drain(..) {
            if reader.is_finished() {
                let _ = reader.join();
            }
        }
    }
}

impl Drop for StartedBrain {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_reader(stream: impl Read + Send + 'static, log: Arc<Mutex<BrainLog>>) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&line);
                    lock_unpoisoned(&log).push(&text);
                }
            }
        }
    })
}

fn wait_for_ready(
    process: &Arc<Mutex<StartedBrain>>,
    timeout: Duration,
    probe_timeout: Duration,
    poll_interval: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        let state = {
            let mut brain = lock(process)?;
            if brain.stopped {
                return Err("the Freefall brain was stopped while starting".into());
            }
            match brain.child.try_wait() {
                Ok(Some(status)) => Readiness::Exited(status),
                Ok(None) => match owner::listener(brain.addr, probe_timeout) {
                    Listener::Freefall => Readiness::Ready,
                    Listener::Nothing => Readiness::Starting,
                    Listener::Other => Readiness::Foreign,
                },
                Err(error) => Readiness::CheckFailed(error.to_string()),
            }
        };
        match state {
            Readiness::Ready => {
                let mut brain = lock(process)?;
                return match brain.child.try_wait() {
                    Ok(None) => Ok(()),
                    Ok(Some(status)) => Err(format!(
                        "the Freefall brain exited before it was ready ({}).{}",
                        describe_status(status),
                        brain.output_suffix()
                    )),
                    Err(error) => Err(format!("could not check the Freefall brain: {error}")),
                };
            }
            Readiness::Exited(status) => {
                stop_process(process);
                let tail = lock(process)?.output_suffix();
                return Err(format!(
                    "the Freefall brain exited before it was ready ({}).{tail}",
                    describe_status(status)
                ));
            }
            Readiness::Foreign => {
                let addr = lock(process)?.addr;
                stop_process(process);
                return Err(format!(
                    "another program took {addr} while the Freefall brain was starting"
                ));
            }
            Readiness::CheckFailed(error) => {
                stop_process(process);
                return Err(format!("could not check the Freefall brain: {error}"));
            }
            Readiness::Starting => {}
        }
        if Instant::now() >= deadline {
            let addr = lock(process)?.addr;
            stop_process(process);
            let tail = lock(process)?.output_suffix();
            return Err(format!(
                "the Freefall brain did not listen on {addr} within {} s, so it was stopped.{tail}",
                timeout.as_secs()
            ));
        }
        thread::sleep(poll_interval);
    }
}

enum Readiness {
    Ready,
    Starting,
    Foreign,
    Exited(ExitStatus),
    CheckFailed(String),
}

impl StartedBrain {
    fn output_suffix(&self) -> String {
        let output = self.output_tail();
        if output.is_empty() {
            " It printed nothing.".into()
        } else {
            format!(" Brain output:\n{output}")
        }
    }
}

fn stop_process(process: &Arc<Mutex<StartedBrain>>) {
    let mut brain = lock_unpoisoned(process);
    brain.stop();
}

fn describe_status(status: ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit code {code}"),
        None => "terminated".into(),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, String> {
    mutex
        .lock()
        .map_err(|_| "the Freefall brain service lock was poisoned".into())
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDirectory {
        path: PathBuf,
    }

    impl TempDirectory {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "freefall-brain-service-{label}-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::SeqCst)
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn only_local_session_urls_are_eligible_for_auto_start() {
        assert_eq!(
            local_endpoint("ws://127.0.0.1:8765/v1/session"),
            Some("127.0.0.1:8765".parse().unwrap())
        );
        assert_eq!(
            local_endpoint("ws://localhost:8765/v1/session"),
            Some("127.0.0.1:8765".parse().unwrap())
        );
        assert_eq!(
            local_endpoint("ws://[::1]:8765/v1/session"),
            Some("[::1]:8765".parse().unwrap())
        );
        assert_eq!(local_endpoint("ws://192.168.1.10:8765/v1/session"), None);
        assert_eq!(local_endpoint("wss://127.0.0.1:8765/v1/session"), None);
        assert_eq!(local_endpoint("ws://127.0.0.1:8765/other"), None);
    }

    #[test]
    fn python_discovery_prefers_bundled_then_repository_venv() {
        let root = TempDirectory::new("discover");
        fs::write(root.path.join("pyproject.toml"), "[project]\nname='test'\n").unwrap();
        let venv_python = root
            .path
            .join(".venv")
            .join(venv_bin_dir())
            .join(python_executable_name());
        fs::create_dir_all(venv_python.parent().unwrap()).unwrap();
        fs::write(&venv_python, b"python").unwrap();
        let nested = root.path.join("clients").join("windows-app").join("target");
        fs::create_dir_all(&nested).unwrap();

        let from_repo = resolve_python(&nested.join("freefall-windows-app.exe"), &root.path).unwrap();
        assert_eq!(from_repo.executable, venv_python);
        assert_eq!(from_repo.root, root.path);
        assert!(!from_repo.bundled);

        let install = root.path.join("install");
        let bundled = install.join("brain").join("python").join(python_executable_name());
        fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        fs::write(&bundled, b"python").unwrap();
        let exe = install.join("bin").join("freefall-windows.exe");
        let from_install = resolve_python(&exe, &root.path).unwrap();
        assert_eq!(from_install.executable, bundled);
        assert_eq!(from_install.root, install);
        assert!(from_install.bundled);
    }

    #[test]
    fn command_has_fixed_arguments_and_only_passes_extra_env_to_the_child() {
        let runtime = PythonRuntime {
            executable: PathBuf::from("python.exe"),
            root: PathBuf::from(r"E:\repo"),
            bundled: false,
        };
        let addr: SocketAddr = "127.0.0.1:8766".parse().unwrap();
        let token = "a".repeat(64);
        let extra = vec![("GEMINI_API_KEY".to_string(), "AIza-secret-test".to_string())];
        let command = brain_command(&runtime, addr, &token, &extra).unwrap();
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "-m",
                "freefall.cli",
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "8766",
                "--only-named-hosted"
            ]
        );
        let envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(envs.contains(&("GEMINI_API_KEY".into(), Some("AIza-secret-test".into()))));
        assert!(envs.contains(&(owner::TOKEN_ENV.into(), Some(token.clone()))));
        assert!(envs.contains(&("FREEFALL_EXIT_WITH_APP".into(), Some("1".into()))));
        assert!(envs.contains(&("PYTHONUNBUFFERED".into(), Some("1".into()))));
        assert!(!args.iter().any(|arg| arg.contains(&token)));
        assert!(!args.iter().any(|arg| arg.contains("AIza-secret-test")));
    }

    #[test]
    fn app_provider_becomes_a_flag_and_keys_are_not_inherited() {
        let runtime = PythonRuntime {
            executable: PathBuf::from("python.exe"),
            root: PathBuf::from(r"E:\repo"),
            bundled: false,
        };
        let addr: SocketAddr = "127.0.0.1:8766".parse().unwrap();
        let extra = vec![
            (
                crate::model_settings::BRAIN_PROVIDER_ENV.into(),
                "deepseek:deepseek-flash".into(),
            ),
            ("DEEPSEEK_API_KEY".into(), "secret".into()),
        ];
        let command = brain_command(&runtime, addr, &"a".repeat(64), &extra).unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|value| value.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--app-provider", "deepseek:deepseek-flash"])
        );
        assert!(command.get_envs().any(|(key, _)| key == "DEEPSEEK_API_KEY"));
        assert!(should_scrub_inherited_key("OPENAI_API_KEY"));
        assert!(should_scrub_inherited_key("google_api_key"));
        assert!(!should_scrub_inherited_key("PATH"));
    }

    #[test]
    fn reserved_environment_names_and_invalid_values_are_rejected() {
        for key in [owner::TOKEN_ENV, "FREEFALL_EXIT_WITH_APP", "PYTHONUNBUFFERED"] {
            let error = validate_extra_env(&[(key.to_string(), "value".into())]).unwrap_err();
            assert!(error.contains("reserved"), "{error}");
        }
        assert!(validate_extra_env(&[("BAD=KEY".into(), "value".into())]).is_err());
        assert!(validate_extra_env(&[("GOOD_KEY".into(), "bad\0value".into())]).is_err());
        assert!(validate_extra_env(&[("GEMINI_API_KEY".into(), "AIza-secret".into())]).is_ok());
    }

    #[test]
    fn log_redacts_owner_token_and_extra_environment_values() {
        let root = TempDirectory::new("redact");
        let log_path = root.path.join("brain.log");
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let key = "AIza-secret-value-1234567890";
        let mut log = BrainLog::open(&log_path, &[token.to_string(), key.to_string()]);
        log.push(&format!("token={token} key={key}\n"));
        assert!(!log.tail().contains(token));
        assert!(!log.tail().contains(key));
        assert_eq!(log.tail(), "token=[redacted] key=[redacted]");
        let written = fs::read_to_string(&log_path).unwrap();
        assert!(!written.contains(token));
        assert!(!written.contains(key));
        assert!(written.contains("[redacted]"));
    }

    #[test]
    fn debug_output_never_displays_the_owner_token() {
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let brain = EnsuredBrain {
            url: "ws://127.0.0.1:8765/v1/session".into(),
            owner_token: Some(token.into()),
            started_by_app: true,
            moved: None,
            generation: 1,
        };
        let debug = format!("{brain:?}");
        assert!(!debug.contains(token));
        assert!(debug.contains("[redacted]"));
    }

    #[test]
    fn a_short_lived_child_that_exits_is_stopped_and_its_output_is_redacted() {
        let Some(python) = resolve_python(&std::env::current_exe().unwrap(), &std::env::current_dir().unwrap()) else {
            return;
        };
        let root = TempDirectory::new("early-exit");
        let log_path = root.path.join("brain.log");
        let secret = "AIza-early-exit-secret";
        let mut command = Command::new(&python.executable);
        command
            .args(["-c", "print('AIza-early-exit-secret', flush=True); raise SystemExit(3)"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let addr: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let process = Arc::new(Mutex::new(
            StartedBrain::spawn(
                command,
                addr,
                &log_path,
                &[secret.to_string()],
                Duration::from_millis(50),
            )
            .unwrap(),
        ));
        let error = wait_for_ready(
            &process,
            Duration::from_secs(2),
            Duration::from_millis(50),
            Duration::from_millis(20),
        )
        .unwrap_err();
        assert!(error.contains("exited before it was ready"), "{error}");
        assert!(error.contains("exit code 3"), "{error}");
        assert!(!error.contains(secret), "{error}");
        let written = fs::read_to_string(&log_path).unwrap();
        assert!(!written.contains(secret));
        assert!(written.contains("[redacted]"));
        assert!(lock_unpoisoned(&process).stopped);
    }

    #[test]
    fn runtime_status_only_marks_an_owned_child_as_restartable() {
        assert_eq!(
            classify_unowned_listener(Listener::Freefall),
            BrainRuntimeStatus {
                state: BrainRuntimeState::Reused,
                running: Some(true),
                can_restart: false,
            }
        );
        assert_eq!(
            classify_unowned_listener(Listener::Nothing),
            BrainRuntimeStatus {
                state: BrainRuntimeState::Stopped,
                running: Some(false),
                can_restart: false,
            }
        );
        assert_eq!(
            classify_unowned_listener(Listener::Other),
            BrainRuntimeStatus {
                state: BrainRuntimeState::Conflict,
                running: Some(false),
                can_restart: false,
            }
        );

        let manager = BrainManager::new(BrainLaunchOptions {
            probe_timeout: Duration::from_millis(20),
            ..BrainLaunchOptions::default()
        });
        let external = manager.runtime_status("wss://brain.example.test/v1/session");
        assert_eq!(
            external,
            BrainRuntimeStatus {
                state: BrainRuntimeState::External,
                running: None,
                can_restart: false,
            }
        );
        let serialized = serde_json::to_value(external).unwrap();
        assert_eq!(serialized["state"], "external");
        assert!(serialized["running"].is_null());
        assert_eq!(serialized["canRestart"], false);
    }

    #[test]
    #[ignore = "starts the repository's real Python brain"]
    fn starts_reuses_and_stops_only_the_brain_it_owns() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let root = TempDirectory::new("real");
        let manager = BrainManager::new(BrainLaunchOptions {
            log_path: root.path.join("brain.log"),
            start_timeout: Duration::from_secs(25),
            ..BrainLaunchOptions::default()
        });
        let url = format!("ws://127.0.0.1:{port}/v1/session");
        let first_env = vec![("FREEFALL_BRAIN_TEST_VALUE".into(), "one".into())];
        let second_env = vec![("FREEFALL_BRAIN_TEST_VALUE".into(), "two".into())];
        let first = manager.ensure_with_env(&url, &first_env).unwrap();
        assert!(first.started_by_app);
        assert!(first.owner_token.as_deref().is_some_and(|token| token.len() == 64));
        assert_eq!(
            manager.runtime_status(&url),
            BrainRuntimeStatus {
                state: BrainRuntimeState::Managed,
                running: Some(true),
                can_restart: true,
            }
        );
        let second = manager.ensure_with_env(&url, &first_env).unwrap();
        assert_eq!(second.url, first.url);
        assert_eq!(second.owner_token, first.owner_token);
        assert_eq!(second.generation, first.generation);
        let restarted = manager.restart(&url, &second_env).unwrap();
        assert!(restarted.started_by_app);
        assert_ne!(restarted.owner_token, first.owner_token);
        assert!(restarted.generation > first.generation);
        assert_eq!(manager.runtime_status(&url).state, BrainRuntimeState::Managed);
        let addr = local_endpoint(&first.url).unwrap();
        assert_eq!(owner::listener(addr, Duration::from_millis(700)), Listener::Freefall);
        manager.stop();
        assert_ne!(owner::listener(addr, Duration::from_millis(300)), Listener::Freefall);
        assert_eq!(manager.runtime_status(&url).state, BrainRuntimeState::Stopped);
    }
}
