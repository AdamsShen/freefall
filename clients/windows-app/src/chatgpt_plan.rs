use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const MAX_OUTPUT_BYTES: usize = 4096;
const MAX_EXPLICIT_PATH: usize = 1024;
const STATUS_TIMEOUT: Duration = Duration::from_secs(15);
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(180);
const PROVIDER: &str = "chatgpt:default";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    Unchecked,
    Missing,
    Chatgpt,
    ApiKey,
    SignedOut,
    Unknown,
}

impl SignInState {
    pub fn usable(self) -> bool {
        self == Self::Chatgpt
    }

    pub fn can_sign_in(self) -> bool {
        matches!(self, Self::SignedOut | Self::ApiKey | Self::Unknown)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInProgress {
    Idle,
    Waiting,
    Cancelled,
    TimedOut,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptPlanStatus {
    pub provider: String,
    pub cli_path: Option<String>,
    pub sign_in: SignInState,
    pub usable: bool,
    pub selected: bool,
    pub progress: SignInProgress,
    pub sign_in_page: Option<String>,
    pub message: Option<String>,
}

impl ChatGptPlanStatus {
    fn new(codex: &Path, sign_in: SignInState, selected: bool, progress: SignInProgress) -> Self {
        Self {
            provider: PROVIDER.into(),
            cli_path: Some(codex.to_string_lossy().into_owned()),
            sign_in,
            usable: sign_in.usable(),
            selected,
            progress,
            sign_in_page: None,
            message: None,
        }
    }
}

pub fn classify_status(exit_code: Option<i32>, output: &str) -> SignInState {
    let text = output.to_ascii_lowercase();
    if exit_code != Some(0) || text.contains("not logged in") || text.contains("signed out") {
        return SignInState::SignedOut;
    }
    if text.contains("chatgpt") {
        return SignInState::Chatgpt;
    }
    if text.contains("api key") {
        return SignInState::ApiKey;
    }
    SignInState::Unknown
}

pub fn classify_sign_in_failure(
    progress: SignInProgress,
    after: SignInState,
    exit_code: Option<i32>,
) -> Option<&'static str> {
    if after.usable() {
        return None;
    }
    match progress {
        SignInProgress::Cancelled => Some("Sign-in cancelled."),
        SignInProgress::TimedOut => Some("Sign-in took longer than 3 minutes, so it stopped. Try again."),
        _ if exit_code != Some(0) => Some("Codex could not finish signing in. Try again."),
        _ if after == SignInState::ApiKey => {
            Some("Codex is still signed in with an API key. Choose Sign in with ChatGPT.")
        }
        _ => Some("Codex did not report a ChatGPT sign-in. Try again."),
    }
}

pub fn sign_in_page(output: &str) -> Option<String> {
    for word in output.split(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>')) {
        let candidate = word.trim_matches(|ch: char| matches!(ch, '.' | ',' | ';' | ')' | '('));
        let Some(rest) = candidate.strip_prefix("https://") else {
            continue;
        };
        if rest != "auth.openai.com" && !rest.starts_with("auth.openai.com/") {
            continue;
        }
        if rest.contains('@') || rest.contains(':') {
            continue;
        }
        return Some(candidate.to_string());
    }
    None
}

pub fn candidate_directories(home: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![
        home.join(".local").join("bin"),
        home.join(".npm-global").join("bin"),
        home.join(".bun").join("bin"),
        home.join(".volta").join("bin"),
        home.join(".cargo").join("bin"),
        home.join("AppData")
            .join("Local")
            .join("Programs")
            .join("Codex"),
    ];
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local_app_data).join("Programs").join("Codex"));
    }
    dirs
}

pub fn path_directories(path: &str, cwd: &Path) -> Vec<PathBuf> {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let mut out = Vec::new();
    for entry in path.split(';').filter(|entry| !entry.is_empty()) {
        let dir = PathBuf::from(entry);
        if !dir.is_absolute() {
            continue;
        }
        let canonical = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if canonical != cwd {
            out.push(dir);
        }
    }
    out
}

#[cfg(windows)]
pub fn trusted_executable(path: &Path) -> bool {
    windows_acl_trusted_executable(path)
}

#[cfg(windows)]
fn windows_acl_trusted_executable(path: &Path) -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::{
        GetTokenInformation, PSECURITY_DESCRIPTOR, TOKEN_GROUPS, TOKEN_QUERY, TokenGroups,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() || !path.is_absolute() || path.as_os_str().len() > MAX_EXPLICIT_PATH {
        return false;
    }
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    if !matches!(extension.as_deref(), Some("exe") | Some("cmd") | Some("bat")) {
        return false;
    }
    let Ok(real) = fs::canonicalize(path) else {
        return false;
    };

    let token = unsafe {
        let mut handle = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle)
            .ok()
            .map(|_| handle)
    };
    let Some(token) = token else {
        return false;
    };
    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let token = OwnedHandle(token);

    let mut bytes = 0u32;
    let groups_result = unsafe { GetTokenInformation(token.0, TokenGroups, None, 0, &mut bytes) };
    if groups_result.is_err() && bytes == 0 {
        return false;
    }
    let mut buffer = vec![0u8; bytes as usize];
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenGroups,
            Some(buffer.as_mut_ptr().cast()),
            bytes,
            &mut bytes,
        )
    }
    .is_err()
    {
        return false;
    }
    let trusted_sids: Vec<Vec<u8>> = unsafe {
        let groups = &*(buffer.as_ptr().cast::<TOKEN_GROUPS>());
        std::slice::from_raw_parts(groups.Groups.as_ptr(), groups.GroupCount as usize)
            .iter()
            .filter(|entry| (entry.Attributes & 0x0000_0007) != 0 && is_trusted_windows_sid(entry.Sid))
            .map(|entry| sid_bytes(entry.Sid))
            .collect()
    };
    let user_sid = unsafe { current_user_sid(token.0) };
    let mut owned_descriptor: Option<PSECURITY_DESCRIPTOR> = None;

    let result = [
        path.to_path_buf(),
        real.clone(),
        path.parent().map(Path::to_path_buf).unwrap_or_default(),
        real.parent().map(Path::to_path_buf).unwrap_or_default(),
    ]
    .into_iter()
    .all(|item| {
        item.is_absolute()
            && unsafe {
                safe_windows_item(&item, user_sid.as_deref(), &trusted_sids, &mut owned_descriptor)
            }
    });
    if let Some(descriptor) = owned_descriptor.take() {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(descriptor.0.cast())));
        }
    }
    result
}

#[cfg(windows)]
unsafe fn sid_bytes(sid: windows::Win32::Security::PSID) -> Vec<u8> {
    use windows::Win32::Security::GetLengthSid;
    unsafe {
        let len = GetLengthSid(sid) as usize;
        std::slice::from_raw_parts(sid.0.cast::<u8>(), len).to_vec()
    }
}

#[cfg(windows)]
unsafe fn is_trusted_windows_sid(sid: windows::Win32::Security::PSID) -> bool {
    unsafe {
        let authority = *sid.0.cast::<u8>().add(0);
        if authority != 5 {
            return false;
        }
        let count = *sid.0.cast::<u8>().add(1) as usize;
        let sub = sid.0.cast::<u32>().add(2);
        if count == 1 && sub.add(0).read_unaligned() == 32 {
            return true;
        }
        count >= 2 && sub.add(0).read_unaligned() == 32 && sub.add(1).read_unaligned() == 544
    }
}

#[cfg(windows)]
unsafe fn current_user_sid(handle: windows::Win32::Foundation::HANDLE) -> Option<Vec<u8>> {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_USER, TokenUser};
    unsafe {
        let mut bytes = 0u32;
        let result = GetTokenInformation(handle, TokenUser, None, 0, &mut bytes);
        if result.is_err() && bytes == 0 {
            return None;
        }
        let mut buffer = vec![0u8; bytes as usize];
        GetTokenInformation(
            handle,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            bytes,
            &mut bytes,
        )
        .ok()?;
        let user = &*(buffer.as_ptr().cast::<TOKEN_USER>());
        Some(sid_bytes(user.User.Sid))
    }
}

#[cfg(windows)]
unsafe fn safe_windows_item(
    path: &Path,
    user_sid: Option<&[u8]>,
    trusted_sids: &[Vec<u8>],
    _descriptor: &mut Option<windows::Win32::Security::PSECURITY_DESCRIPTOR>,
) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Security::{
        ACL, ACCESS_ALLOWED_ACE, ACCESS_DENIED_ACE, ACE_HEADER, ACL_SIZE_INFORMATION,
        DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, GetFileSecurityW,
        GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, AclSizeInformation,
    };
    use windows::Win32::Storage::FileSystem::FILE_GENERIC_WRITE;
    use windows::core::BOOL;
    use windows::core::PCWSTR;

    unsafe {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let name = PCWSTR(wide.as_ptr());
        let flags = (OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION).0;
        let mut needed = 0u32;
        let _ = GetFileSecurityW(name, flags, None, 0, &mut needed);
        if needed == 0 || needed > 64 * 1024 {
            return false;
        }
        let mut buffer = vec![0u8; needed as usize];
        let sd = PSECURITY_DESCRIPTOR(buffer.as_mut_ptr().cast());
        if !GetFileSecurityW(name, flags, Some(sd), needed, &mut needed).as_bool() {
            return false;
        }
        let mut owner: PSID = PSID::default();
        let mut owner_defaulted = BOOL::default();
        let mut dacl_present = BOOL::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut dacl_defaulted = BOOL::default();
        let owner_result = GetSecurityDescriptorOwner(sd, &mut owner, &mut owner_defaulted);
        let dacl_result = GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted);
        if owner_result.is_err()
            || dacl_result.is_err()
            || !dacl_present.as_bool()
            || dacl.is_null()
        {
            return false;
        }
        let owner_bytes = sid_bytes(owner);
        let owner_ok = user_sid.is_some_and(|sid| sid == owner_bytes)
            || trusted_sids.iter().any(|sid| sid == &owner_bytes);
        if !owner_ok {
            return false;
        }
        let mut info = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        if GetAclInformation(
            dacl.cast_const(),
            (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
        .is_err()
        {
            return false;
        }
        let mut denied_writers = BTreeSet::new();
        for index in 0..info.AceCount {
            let mut ace: *mut std::ffi::c_void = std::ptr::null_mut();
            if GetAce(dacl.cast_const(), index, &mut ace).is_err() || ace.is_null() {
                return false;
            }
            let header = &*(ace.cast::<ACE_HEADER>());
            let sid = match header.AceType {
                0x00 => {
                    let allowed = &*(ace.cast::<ACCESS_ALLOWED_ACE>());
                    if allowed.Mask & FILE_GENERIC_WRITE.0 == 0 {
                        continue;
                    }
                    let start = std::ptr::addr_of!(allowed.SidStart).cast::<u8>();
                    PSID(start.cast_mut().cast())
                }
                0x01 => {
                    let denied = &*(ace.cast::<ACCESS_DENIED_ACE>());
                    if denied.Mask & FILE_GENERIC_WRITE.0 == 0 {
                        continue;
                    }
                    let start = std::ptr::addr_of!(denied.SidStart).cast::<u8>();
                    denied_writers.insert(sid_bytes(PSID(start.cast_mut().cast())));
                    continue;
                }
                _ => return false,
            };
            let bytes = sid_bytes(sid);
            if denied_writers.contains(&bytes) {
                continue;
            }
            let allowed = user_sid.is_some_and(|user| user == bytes)
                || trusted_sids.iter().any(|trusted| trusted == &bytes);
            if !allowed {
                return false;
            }
        }
        let _ = (owner_defaulted, dacl_defaulted);
        true
    }
}

#[cfg(not(windows))]
pub fn trusted_executable(path: &Path) -> bool {
    path.is_absolute() && fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
}

pub fn find_codex(
    explicit: Option<&str>,
    home: &Path,
    path: &str,
    cwd: &Path,
) -> Option<PathBuf> {
    let explicit = explicit.map(str::trim).filter(|value| !value.is_empty());
    if let Some(explicit) = explicit {
        if explicit.len() > MAX_EXPLICIT_PATH {
            return None;
        }
        let path = PathBuf::from(explicit);
        return (path.is_absolute() && trusted_executable(&path)).then_some(path);
    }
    let mut seen = BTreeSet::new();
    for dir in candidate_directories(home)
        .into_iter()
        .chain(path_directories(path, cwd))
    {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let candidate = dir.join("codex.exe");
        if trusted_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn child_env(codex: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::env::vars()
        .filter(|(key, _)| !key.starts_with("FREEFALL_"))
        .filter(|(key, _)| !key.ends_with("_API_KEY") && !key.contains("TOKEN") && !key.contains("SECRET"))
        .collect();
    let mut path = Vec::new();
    if let Some(parent) = codex.parent() {
        path.push(parent.to_path_buf());
    }
    path.extend(candidate_directories(&home_dir()));
    path.push(PathBuf::from("C:\\Windows\\System32"));
    let joined = path
        .into_iter()
        .map(|dir| dir.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(";");
    out.retain(|(key, _)| key != "PATH");
    out.push(("PATH".into(), joined));
    out
}

fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users\\default"))
}

fn hidden_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

fn bounded_output(path: &Path, args: &[&str]) -> Result<(Option<i32>, String), String> {
    let mut child = hidden_command(path)
        .args(args)
        .env_clear()
        .envs(child_env(path))
        .current_dir(home_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not run Codex CLI: {error}"))?;
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let reader = thread::Builder::new()
        .name("freefall-codex-status".into())
        .spawn(move || {
            let mut text = String::new();
            if let Some(mut stdout) = stdout.take() {
                let _ = stdout.read_to_string(&mut text);
            }
            if let Some(mut stderr) = stderr.take() {
                let mut tail = String::new();
                let _ = stderr.read_to_string(&mut tail);
                text.push('\n');
                text.push_str(&tail);
            }
            text.truncate(MAX_OUTPUT_BYTES);
            text
        })
        .map_err(|error| format!("could not read Codex CLI: {error}"))?;
    let started = Instant::now();
    loop {
        if let Ok(status) = child.try_wait() {
            let text = reader.join().unwrap_or_default();
            return Ok((status.and_then(|status| status.code()), text));
        }
        if started.elapsed() >= STATUS_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            drop(reader);
            return Err("Codex CLI status check timed out".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn probe_status(codex: &Path, selected: bool) -> ChatGptPlanStatus {
    let sign_in = bounded_output(codex, &["login", "status"])
        .map(|(code, text)| classify_status(code, &text))
        .unwrap_or(SignInState::Unknown);
    ChatGptPlanStatus::new(codex, sign_in, selected, SignInProgress::Idle)
}

#[derive(Debug)]
struct SignInJob {
    child: Arc<Mutex<Child>>,
    cancelled: Arc<AtomicBool>,
    status: Arc<Mutex<ChatGptPlanStatus>>,
}

pub struct ChatGptSignIn {
    jobs: Arc<Mutex<HashMap<String, SignInJob>>>,
}

impl Default for ChatGptSignIn {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatGptSignIn {
    pub fn new() -> Self {
        Self {
            jobs: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn start(&self, codex: &Path, selected: bool) -> Result<ChatGptPlanStatus, String> {
        self.cancel(codex);
        let mut child = hidden_command(codex)
            .arg("login")
            .env_clear()
            .envs(child_env(codex))
            .current_dir(home_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start Codex sign-in: {error}"))?;
        let stdout = child.stdout.take().ok_or_else(|| "Codex sign-in has no output".to_string())?;
        let stderr = child.stderr.take().ok_or_else(|| "Codex sign-in has no errors".to_string())?;
        let child = Arc::new(Mutex::new(child));
        let cancelled = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(ChatGptPlanStatus::new(
            codex,
            SignInState::Unchecked,
            selected,
            SignInProgress::Waiting,
        )));
        let key = codex.to_string_lossy().into_owned();
        self.jobs.lock().unwrap_or_else(|error| error.into_inner()).insert(
            key.clone(),
            SignInJob {
                child: Arc::clone(&child),
                cancelled: Arc::clone(&cancelled),
                status: Arc::clone(&status),
            },
        );
        let jobs = Arc::clone(&self.jobs);
        let worker_status = Arc::clone(&status);
        let worker_cancelled = Arc::clone(&cancelled);
        let worker_child = Arc::clone(&child);
        let worker_key = key.clone();
        let worker_codex = codex.to_path_buf();
        thread::Builder::new()
            .name("freefall-codex-signin".into())
            .spawn(move || {
                let combined = Arc::new(Mutex::new(String::new()));
                let stdout_lines = BufReader::new(stdout);
                let stderr_lines = BufReader::new(stderr);
                let stderr_done = Arc::new(AtomicBool::new(false));
                let err_done = Arc::clone(&stderr_done);
                let err_combined = Arc::clone(&combined);
                let reader = thread::spawn(move || {
                    for line in stderr_lines.lines().map_while(Result::ok) {
                        let mut text = err_combined.lock().unwrap_or_else(|e| e.into_inner());
                        if text.len() < MAX_OUTPUT_BYTES {
                            text.push_str(&line);
                            text.push('\n');
                        }
                    }
                    err_done.store(true, Ordering::SeqCst);
                });
                for line in stdout_lines.lines().map_while(Result::ok) {
                    let mut text = combined.lock().unwrap_or_else(|e| e.into_inner());
                    if text.len() < MAX_OUTPUT_BYTES {
                        text.push_str(&line);
                        text.push('\n');
                    }
                    if let Some(page) = sign_in_page(&line)
                        && let Some(url) = worker_status.lock().unwrap_or_else(|e| e.into_inner()).sign_in_page.as_ref()
                        && url == &page
                    {
                        continue;
                    }
                    if let Some(page) = sign_in_page(&line) {
                        let mut current = worker_status.lock().unwrap_or_else(|e| e.into_inner());
                        current.sign_in_page = Some(page);
                    }
                }
                let _ = reader.join();
                let mut exit_code = None;
                let started = Instant::now();
                let stdout_done = Arc::new(AtomicBool::new(true));
                let out_done = Arc::clone(&stdout_done);
                loop {
                    if let Ok(status) = worker_child
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .try_wait()
                    {
                        exit_code = status.and_then(|status| status.code());
                        break;
                    }
                    if worker_cancelled.load(Ordering::SeqCst) {
                        let _ = worker_child.lock().unwrap_or_else(|e| e.into_inner()).kill();
                        break;
                    }
                    if started.elapsed() >= SIGN_IN_TIMEOUT {
                        let _ = worker_child.lock().unwrap_or_else(|e| e.into_inner()).kill();
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                stdout_done.store(false, Ordering::SeqCst);
                let timed_out = (!stderr_done.load(Ordering::SeqCst)
                    || !out_done.load(Ordering::SeqCst))
                    && started.elapsed() >= SIGN_IN_TIMEOUT;
                let cancelled = worker_cancelled.load(Ordering::SeqCst);
                let selected_now = worker_status
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .selected;
                let after = if worker_cancelled.load(Ordering::SeqCst) {
                    SignInState::Unchecked
                } else {
                    probe_status(&worker_codex, selected_now).sign_in
                };
                let progress = if cancelled {
                    SignInProgress::Cancelled
                } else if timed_out {
                    SignInProgress::TimedOut
                } else if after.usable() {
                    SignInProgress::Idle
                } else {
                    SignInProgress::Failed
                };
                let mut current = worker_status.lock().unwrap_or_else(|e| e.into_inner());
                current.sign_in = after;
                current.usable = current.sign_in.usable();
                current.progress = progress;
                current.message = classify_sign_in_failure(progress, current.sign_in, exit_code).map(str::to_string);
                jobs.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&worker_key);
            })
            .map_err(|error| {
                let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
                self.jobs.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                format!("could not monitor Codex sign-in: {error}")
            })?;
        Ok(status.lock().unwrap_or_else(|error| error.into_inner()).clone())
    }

    pub fn status(&self, codex: &Path) -> Option<ChatGptPlanStatus> {
        self.jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&codex.to_string_lossy().into_owned())
            .map(|job| job.status.lock().unwrap_or_else(|error| error.into_inner()).clone())
    }

    pub fn cancel(&self, codex: &Path) -> Option<ChatGptPlanStatus> {
        let job = self
            .jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&codex.to_string_lossy().into_owned());
        let job = job?;
        job.cancelled.store(true, Ordering::SeqCst);
        let _ = job.child.lock().unwrap_or_else(|error| error.into_inner()).kill();
        let mut status = job.status.lock().unwrap_or_else(|error| error.into_inner());
        status.progress = SignInProgress::Cancelled;
        status.message = Some("Sign-in cancelled.".into());
        Some(status.clone())
    }

    pub fn cancel_all(&self) {
        let keys: Vec<String> = self
            .jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .keys()
            .cloned()
            .collect();
        for key in keys {
            if let Some(job) = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).remove(&key) {
                job.cancelled.store(true, Ordering::SeqCst);
                let _ = job.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
            }
        }
    }
}

impl Drop for ChatGptSignIn {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_classification_never_keeps_raw_output() {
        assert_eq!(classify_status(Some(0), "signed in with ChatGPT plan"), SignInState::Chatgpt);
        assert_eq!(classify_status(Some(0), "API key (sk-...)"), SignInState::ApiKey);
        assert_eq!(classify_status(Some(1), "not logged in"), SignInState::SignedOut);
        assert_eq!(classify_status(None, "anything"), SignInState::SignedOut);
        assert_eq!(classify_status(Some(0), "something else"), SignInState::Unknown);
    }

    #[test]
    fn sign_in_link_only_allows_openai_auth_https() {
        assert_eq!(sign_in_page("Open https://auth.openai.com/oauth/authorize?x=1 in your browser"), Some("https://auth.openai.com/oauth/authorize?x=1".into()));
        assert_eq!(sign_in_page("https://auth.openai.com.evil.test/login"), None);
        assert_eq!(sign_in_page("http://auth.openai.com/login"), None);
        assert_eq!(sign_in_page("https://auth.openai.com@evil.test/login"), None);
        assert_eq!(sign_in_page("visit https://example.com then https://auth.openai.com/login"), Some("https://auth.openai.com/login".into()));
    }

    #[test]
    fn sign_in_failure_reports_category_without_credentials() {
        assert_eq!(classify_sign_in_failure(SignInProgress::Cancelled, SignInState::SignedOut, None), Some("Sign-in cancelled."));
        assert_eq!(classify_sign_in_failure(SignInProgress::TimedOut, SignInState::SignedOut, None), Some("Sign-in took longer than 3 minutes, so it stopped. Try again."));
        assert_eq!(classify_sign_in_failure(SignInProgress::Failed, SignInState::Chatgpt, Some(0)), None);
    }

    #[test]
    fn relative_and_current_directory_codex_is_rejected() {
        let cwd = std::env::temp_dir();
        assert_eq!(find_codex(Some("codex.exe"), &cwd, "", &cwd), None);
        assert_eq!(find_codex(Some("..\\codex.exe"), &cwd, "", &cwd), None);
    }

    #[test]
    fn child_env_strips_api_keys_and_secrets() {
        let env = child_env(Path::new("C:\\Programs\\Codex\\codex.exe"));
        assert!(env.iter().all(|(key, _)| !key.ends_with("_API_KEY")));
        assert!(env.iter().all(|(key, _)| !key.contains("SECRET")));
        assert!(env.iter().any(|(key, _)| key == "PATH"));
    }
}
