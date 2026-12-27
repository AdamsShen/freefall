use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use freefall_client_core::host::HostEvent;
use freefall_client_core::lines::{Line, parse as parse_line};
use freefall_protocol::{ClockReport, CommandResult, TaskId};
use serde::{Deserialize, Serialize};

const SCHEMA_VERSION: u32 = 1;
const RETAIN_RECORDS: usize = 200;
const MAX_TITLE_CHARS: usize = 500;
const MAX_STEP_CHARS: usize = 500;
const MAX_NOTES: usize = 20;
const MAX_NOTE_CHARS: usize = 1_000;
const MAX_STEPS: usize = 500;

static NEXT_RECORD: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Done,
    Active,
    Waiting,
    Todo,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepClocks {
    pub see: Option<f64>,
    pub send: Option<f64>,
    pub think: Option<f64>,
    pub act: Option<f64>,
    pub app: Option<f64>,
    pub check: Option<f64>,
}

impl StepClocks {
    pub fn total_ms(&self) -> f64 {
        [self.see, self.send, self.think, self.act, self.app, self.check]
            .into_iter()
            .flatten()
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryStep {
    pub id: String,
    pub line: String,
    pub text: String,
    pub status: StepStatus,
    pub ok: bool,
    #[serde(default)]
    pub via: String,
    #[serde(default)]
    pub clocks: StepClocks,
    #[serde(default)]
    pub waited_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord {
    pub id: String,
    pub run: String,
    pub title: String,
    #[serde(default)]
    pub title_redacted: bool,
    pub state: String,
    pub mode: String,
    #[serde(default)]
    pub started_at_ms: Option<u64>,
    #[serde(default)]
    pub ended_at_ms: Option<u64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub steps: Vec<HistoryStep>,
}

impl TaskRecord {
    pub fn duration(&self) -> Option<u64> {
        self.duration_ms
            .or_else(|| Some(self.ended_at_ms?.saturating_sub(self.started_at_ms?)))
    }

    pub fn landed(&self) -> bool {
        self.state == "done"
    }

    pub fn replayable(&self) -> bool {
        !self.title_redacted && !self.title.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayRequest {
    pub task_id: String,
    pub text: String,
    pub replay: bool,
    pub mode: String,
}

impl ReplayRequest {
    pub fn into_input(&self) -> freefall_protocol::brain::InputTextAppend {
        freefall_protocol::brain::InputTextAppend {
            text: self.text.clone(),
            replay: Some(true),
            routine_only: None,
            spoken: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryFile {
    version: u32,
    records: Vec<TaskRecord>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LoadedHistory {
    pub records: Vec<TaskRecord>,
    pub warning: Option<String>,
    pub migrated_legacy: usize,
}

#[derive(Debug, Clone)]
enum PendingKind {
    Step(PendingStep),
    Result { session: String, result: CommandResult },
    Clock { session: String, report: ClockReport },
}

#[derive(Debug, Clone)]
struct PendingStep {
    session: String,
    step: HistoryStep,
    ephemeral_typed: Option<String>,
}

#[derive(Debug, Clone)]
struct ConfirmWait {
    cmd_id: String,
    started_at_ms: u64,
}

#[derive(Debug, Clone)]
struct TypedCandidate {
    raw: String,
    redacted: String,
}

pub struct HistoryRecorder {
    records: Vec<TaskRecord>,
    pending: Vec<PendingKind>,
    session: Option<String>,
    mode: String,
    confirmations: HashMap<String, ConfirmWait>,
    waited_before_step: HashMap<(String, String), f64>,
    typed_values: HashMap<String, Vec<String>>,
    typed_titles: HashMap<String, TypedCandidate>,
}

impl HistoryRecorder {
    pub fn new(mode: impl Into<String>) -> Self {
        Self {
            records: Vec::new(),
            pending: Vec::new(),
            session: None,
            mode: mode.into(),
            confirmations: HashMap::new(),
            waited_before_step: HashMap::new(),
            typed_values: HashMap::new(),
            typed_titles: HashMap::new(),
        }
    }

    pub fn from_records(records: Vec<TaskRecord>, mode: impl Into<String>) -> Self {
        let mut recorder = Self::new(mode);
        recorder.records = records;
        recorder
    }

    pub fn records(&self) -> &[TaskRecord] {
        &self.records
    }

    pub fn records_for_disk(&self) -> Vec<TaskRecord> {
        retain_records(&self.records, self.session.as_deref())
    }

    pub fn search(&self, query: &str) -> Vec<TaskRecord> {
        let needle = query.trim().to_lowercase();
        self.records
            .iter()
            .filter(|task| {
                needle.is_empty()
                    || task.title.to_lowercase().contains(&needle)
                    || task.notes.iter().any(|note| note.to_lowercase().contains(&needle))
                    || task.steps.iter().any(|step| step.text.to_lowercase().contains(&needle))
            })
            .cloned()
            .collect()
    }

    pub fn set_mode(&mut self, mode: impl Into<String>) {
        self.mode = mode.into();
    }

    pub fn connected(&mut self, session: &str) {
        if self.session.as_deref() != Some(session) {
            self.pending.clear();
            self.confirmations.clear();
            self.waited_before_step.clear();
            self.typed_values.clear();
            self.typed_titles.clear();
        }
        self.session = Some(session.to_string());
        for task in &mut self.records {
            if !session_belongs(&task.run, session) && matches!(task.state.as_str(), "active" | "queued") {
                task.state = "stopped".into();
            }
        }
    }

    pub fn interrupted_after_restart(&mut self, now_ms: u64) {
        for task in &mut self.records {
            if matches!(task.state.as_str(), "active" | "queued") {
                task.state = "stopped".into();
                task.ended_at_ms = Some(now_ms);
                task.duration_ms = Some(now_ms.saturating_sub(task.started_at_ms.unwrap_or(now_ms)));
            }
        }
        self.session = None;
    }

    pub fn apply(&mut self, event: HostEvent, now_ms: u64) {
        match event {
            HostEvent::Connected { session, .. } => self.connected(&session),
            HostEvent::Task {
                task_id,
                state,
                title,
                notes,
                origin: _,
            } => {
                if matches!(state.as_str(), "done" | "stopped") {
                    self.finish_all_confirmations(now_ms);
                }
                self.update_task(task_id, state, title, notes, now_ms)
            }
            HostEvent::Commands(commands) => {
                for command in commands.cmds {
                    self.finish_confirmation_for_cmd(&command.cmd_id, now_ms);
                    let (line, text, typed) = describe_command(&command.line);
                    let run = self.active_run();
                    if let Some(value) = typed.as_ref() {
                        self.remember_secret(run.as_deref(), value);
                        if let Some(run) = run.as_deref() {
                            if let Some(candidate) = self.typed_titles.get(run) {
                                if candidate.raw == *value {
                                    let redacted = candidate.redacted.clone();
                                    if let Some(task) = self.records.iter_mut().find(|task| task.run == run) {
                                        task.title = redacted;
                                        task.title_redacted = true;
                                    }
                                }
                            }
                        }
                    }
                    let step = HistoryStep {
                        id: command.cmd_id.clone(),
                        line,
                        text,
                        status: StepStatus::Waiting,
                        ok: true,
                        via: String::new(),
                        clocks: StepClocks::default(),
                        waited_ms: self.waited_before_step.remove(&(self.session_key(), command.cmd_id)),
                    };
                    let pending = PendingStep {
                        session: self.session_key(),
                        step,
                        ephemeral_typed: typed,
                    };
                    if !self.apply_step(pending.clone()) {
                        self.pending.push(PendingKind::Step(pending));
                    }
                }
            }
            HostEvent::CommandResult(result) => {
                self.finish_confirmation_for_cmd(&result.cmd_id, now_ms);
                let session = self.session_key();
                if !self.apply_result(&session, &result) {
                    self.pending.push(PendingKind::Result { session, result });
                }
            }
            HostEvent::Clock(report) => {
                self.finish_confirmation_for_cmd(&report.cmd_id, now_ms);
                let session = self.session_key();
                if !self.apply_clock(&session, &report) {
                    self.pending.push(PendingKind::Clock { session, report });
                }
            }
            HostEvent::Confirm { id, cmd_id, .. } => {
                if let Some(cmd_id) = cmd_id {
                    self.confirmations.insert(
                        id,
                        ConfirmWait {
                            cmd_id,
                            started_at_ms: now_ms,
                        },
                    );
                }
            }
            _ => {}
        }
    }

    pub fn finish_confirmation(&mut self, confirm_id: &str, now_ms: u64) {
        let Some(wait) = self.confirmations.remove(confirm_id) else {
            return;
        };
        let waited = now_ms.saturating_sub(wait.started_at_ms) as f64;
        if !self.apply_wait(&wait.cmd_id, waited) {
            self.waited_before_step
                .insert((self.session_key(), wait.cmd_id), waited);
        }
    }

    fn finish_confirmation_for_cmd(&mut self, cmd_id: &str, now_ms: u64) {
        let ids = self
            .confirmations
            .iter()
            .filter(|(_, wait)| wait.cmd_id == cmd_id)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in ids {
            self.finish_confirmation(&id, now_ms);
        }
    }

    fn finish_all_confirmations(&mut self, now_ms: u64) {
        let ids = self.confirmations.keys().cloned().collect::<Vec<_>>();
        for id in ids {
            self.finish_confirmation(&id, now_ms);
        }
    }

    pub fn replay_request(&self, task_id: &str) -> Result<ReplayRequest, String> {
        let task = self
            .records
            .iter()
            .find(|task| task.id == task_id)
            .ok_or_else(|| "history record was not found".to_string())?;
        if !task.replayable() {
            return Err("this record has no safely replayable request".into());
        }
        Ok(ReplayRequest {
            task_id: task.id.clone(),
            text: task.title.clone(),
            replay: true,
            mode: "dry-run".into(),
        })
    }

    pub fn redacted_log(&self, task_id: &str) -> Result<String, String> {
        let task = self
            .records
            .iter()
            .find(|task| task.id == task_id)
            .ok_or_else(|| "history record was not found".to_string())?;
        Ok(task
            .steps
            .iter()
            .map(|step| format!("{}\t{:.2} s", step.line, step.clocks.total_ms() / 1000.0))
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn session_key(&self) -> String {
        self.session.clone().unwrap_or_default()
    }

    fn active_run(&self) -> Option<String> {
        let session = self.session.as_ref()?;
        self.records
            .iter()
            .find(|task| task.state == "active" && session_belongs(&task.run, session))
            .map(|task| task.run.clone())
    }

    fn update_task(&mut self, task_id: TaskId, state: String, title: String, notes: Vec<String>, now_ms: u64) {
        let run = format!("{}/{}", self.session_key(), task_id_key(&task_id));
        let title = clean_text(&title, MAX_TITLE_CHARS);
        let candidate = typed_request(&title);
        let notes: Vec<String> = notes
            .into_iter()
            .take(MAX_NOTES)
            .map(|note| clean_text(&note, MAX_NOTE_CHARS))
            .collect();
        if let Some(index) = self.records.iter().position(|task| task.run == run) {
            let task = &mut self.records[index];
            if !task.title_redacted {
                task.title = title.clone();
                if let Some(candidate) = candidate {
                    self.typed_titles.insert(run.clone(), candidate);
                }
            }
            task.state = state.clone();
            task.notes = notes;
            if matches!(state.as_str(), "done" | "stopped") {
                task.ended_at_ms.get_or_insert(now_ms);
                task.duration_ms = Some(
                    task.ended_at_ms
                        .unwrap_or(now_ms)
                        .saturating_sub(task.started_at_ms.unwrap_or(now_ms)),
                );
            }
        } else {
            let end = matches!(state.as_str(), "done" | "stopped");
            self.records.insert(
                0,
                TaskRecord {
                    id: new_record_id(now_ms),
                    run: run.clone(),
                    title,
                    title_redacted: false,
                    state: state.clone(),
                    mode: self.mode.clone(),
                    started_at_ms: Some(now_ms),
                    ended_at_ms: end.then_some(now_ms),
                    duration_ms: end.then_some(0),
                    notes,
                    steps: Vec::new(),
                },
            );
            if let Some(candidate) = candidate {
                self.typed_titles.insert(run.clone(), candidate);
            }
        }
        self.records = retain_records(&self.records, self.session.as_deref());
        self.flush_pending();
        self.scrub_task_secrets(&run);
        if matches!(state.as_str(), "done" | "stopped") {
            self.typed_values.remove(&run);
            self.typed_titles.remove(&run);
        }
    }

    fn scrub_task_secrets(&mut self, run: &str) {
        let secrets = self.typed_values.get(run).cloned();
        let candidate = self.typed_titles.get(run).cloned();
        let Some(task) = self.records.iter_mut().find(|task| task.run == run) else {
            return;
        };
        if let Some(candidate) = candidate
            && secrets
                .as_ref()
                .is_some_and(|values| values.iter().any(|value| value == &candidate.raw))
        {
            task.title = candidate.redacted.clone();
            task.title_redacted = true;
        } else if let Some(values) = secrets.as_ref() {
            let scrubbed = scrub_secrets(&task.title, Some(values));
            if scrubbed != task.title {
                task.title = scrubbed;
                task.title_redacted = true;
            }
        }
        if secrets.as_ref().is_some_and(|values| !values.is_empty()) {
            task.notes = task
                .notes
                .iter()
                .map(|note| scrub_secrets(note, secrets.as_ref()))
                .collect();
        }
    }

    fn remember_secret(&mut self, run: Option<&str>, value: &str) {
        if value.is_empty() {
            return;
        }
        let run = run.unwrap_or_default().to_string();
        self.typed_values.entry(run).or_default().push(value.to_string());
    }

    fn apply_step(&mut self, pending: PendingStep) -> bool {
        let Some(index) = self
            .records
            .iter()
            .position(|task| task.state == "active" && session_belongs(&task.run, &pending.session))
        else {
            return false;
        };
        if self.records[index].steps.len() >= MAX_STEPS {
            return true;
        }
        let run = self.records[index].run.clone();
        let mut step = pending.step;
        if let Some(value) = pending.ephemeral_typed {
            self.remember_secret(Some(&run), &value);
        }
        if let Some(report) = self.take_pending_clock(&pending.session, &step.id) {
            apply_clocks(&mut step, &report);
        }
        if let Some(result) = self.take_pending_result(&pending.session, &step.id) {
            step.ok = result.ok;
            step.status = if result.ok {
                StepStatus::Done
            } else {
                StepStatus::Failed
            };
        }
        let task = &mut self.records[index];
        if let Some(index) = task.steps.iter().position(|old| old.id == step.id) {
            let old = &task.steps[index];
            if step.status == StepStatus::Waiting && old.status != StepStatus::Waiting {
                step.status = old.status;
                step.ok = old.ok;
            }
            if step.clocks == StepClocks::default() {
                step.clocks = old.clocks.clone();
            }
            step.waited_ms = step.waited_ms.or(old.waited_ms);
            task.steps[index] = step;
        } else {
            task.steps.push(step);
        }
        true
    }

    fn apply_result(&mut self, session: &str, result: &CommandResult) -> bool {
        let Some(task) = self.records.iter_mut().find(|task| {
            task.state == "active"
                && session_belongs(&task.run, session)
                && task.steps.iter().any(|step| step.id == result.cmd_id)
        }) else {
            return false;
        };
        if let Some(step) = task.steps.iter_mut().find(|step| step.id == result.cmd_id) {
            step.ok = result.ok;
            step.status = if result.ok {
                StepStatus::Done
            } else {
                StepStatus::Failed
            };
        }
        true
    }

    fn apply_clock(&mut self, session: &str, report: &ClockReport) -> bool {
        let Some(task) = self.records.iter_mut().find(|task| {
            task.state == "active"
                && session_belongs(&task.run, session)
                && task.steps.iter().any(|step| step.id == report.cmd_id)
        }) else {
            return false;
        };
        if let Some(step) = task.steps.iter_mut().find(|step| step.id == report.cmd_id) {
            apply_clocks(step, report);
        }
        true
    }

    fn apply_wait(&mut self, cmd_id: &str, waited: f64) -> bool {
        let session = self.session_key();
        let Some(step) = self
            .records
            .iter_mut()
            .filter(|task| task.state == "active" && session_belongs(&task.run, &session))
            .flat_map(|task| task.steps.iter_mut())
            .find(|step| step.id == cmd_id)
        else {
            return false;
        };
        step.waited_ms = Some(step.waited_ms.unwrap_or(0.0) + waited);
        true
    }

    fn take_pending_clock(&mut self, session: &str, cmd_id: &str) -> Option<ClockReport> {
        let index = self.pending.iter().position(|item| {
            matches!(
                item,
                PendingKind::Clock {
                    session: pending_session,
                    report,
                } if pending_session == session && report.cmd_id == cmd_id
            )
        })?;
        match self.pending.remove(index) {
            PendingKind::Clock { report, .. } => Some(report),
            _ => None,
        }
    }

    fn take_pending_result(&mut self, session: &str, cmd_id: &str) -> Option<CommandResult> {
        let index = self.pending.iter().position(|item| {
            matches!(
                item,
                PendingKind::Result {
                    session: pending_session,
                    result,
                } if pending_session == session && result.cmd_id == cmd_id
            )
        })?;
        match self.pending.remove(index) {
            PendingKind::Result { result, .. } => Some(result),
            _ => None,
        }
    }

    fn flush_pending(&mut self) {
        loop {
            let mut moved = false;
            let pending = std::mem::take(&mut self.pending);
            for item in pending {
                match item {
                    PendingKind::Step(step) => {
                        if !self.apply_step(step.clone()) {
                            self.pending.push(PendingKind::Step(step));
                        } else {
                            moved = true;
                        }
                    }
                    PendingKind::Result { session, result } => {
                        if !self.apply_result(&session, &result) {
                            self.pending.push(PendingKind::Result { session, result });
                        } else {
                            moved = true;
                        }
                    }
                    PendingKind::Clock { session, report } => {
                        if !self.apply_clock(&session, &report) {
                            self.pending.push(PendingKind::Clock { session, report });
                        } else {
                            moved = true;
                        }
                    }
                }
            }
            if !moved {
                break;
            }
        }
    }
}

pub struct HistoryStore {
    path: PathBuf,
    writable: bool,
}

impl HistoryStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            writable: true,
        }
    }

    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_HISTORY_PATH") {
            return PathBuf::from(path);
        }
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(".freefall")
            .join("history.json")
    }

    pub fn load(&mut self, now_ms: u64) -> LoadedHistory {
        let legacy = self.path.parent().map(|parent| parent.join("windows-history.jsonl"));
        self.load_with_legacy(now_ms, legacy.as_deref())
    }

    fn load_with_legacy(&mut self, now_ms: u64, legacy: Option<&Path>) -> LoadedHistory {
        if self.path.exists() {
            match fs::read(&self.path)
                .map_err(|error| format!("could not read history: {error}"))
                .and_then(|bytes| {
                    serde_json::from_slice::<HistoryFile>(&bytes)
                        .map_err(|error| format!("history file is not valid: {error}"))
                }) {
                Ok(file) if file.version == SCHEMA_VERSION => {
                    return LoadedHistory {
                        records: sanitize_records(file.records),
                        warning: None,
                        migrated_legacy: 0,
                    };
                }
                Ok(file) => {
                    self.writable = false;
                    let warning = format!("history schema {} is unsupported; the file was preserved", file.version);
                    return LoadedHistory {
                        records: Vec::new(),
                        warning: Some(warning),
                        migrated_legacy: 0,
                    };
                }
                Err(error) => {
                    let quarantine = self.quarantine(now_ms);
                    return LoadedHistory {
                        records: Vec::new(),
                        warning: Some(format!(
                            "{error}; preserved as {}",
                            quarantine
                                .as_deref()
                                .map(|path| path.display().to_string())
                                .unwrap_or_else(|_| "an unreadable copy".into())
                        )),
                        migrated_legacy: 0,
                    };
                }
            }
        }
        let legacy_records = legacy.map(read_legacy).unwrap_or_default();
        let legacy_records = sanitize_records(legacy_records);
        let migrated = legacy_records.len();
        LoadedHistory {
            records: legacy_records,
            warning: None,
            migrated_legacy: migrated,
        }
    }

    pub fn save(&self, records: Vec<TaskRecord>) -> Result<(), String> {
        if !self.writable {
            return Err("history file uses an unsupported schema and was not overwritten".into());
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(&HistoryFile {
            version: SCHEMA_VERSION,
            records,
        })
        .map_err(|error| error.to_string())?;
        let temporary = self.path.with_extension(format!(
            "tmp-{}-{}",
            std::process::id(),
            NEXT_RECORD.fetch_add(1, Ordering::Relaxed)
        ));
        {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temporary)
                .map_err(|error| error.to_string())?;
            file.write_all(&bytes).map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
        }
        replace_file(&temporary, &self.path).inspect_err(|_| {
            let _ = fs::remove_file(&temporary);
        })
    }

    fn quarantine(&self, now_ms: u64) -> Result<PathBuf, String> {
        let backup = self.path.with_extension(format!("corrupt-{now_ms}"));
        fs::rename(&self.path, &backup).map_err(|error| error.to_string())?;
        Ok(backup)
    }
}

fn read_legacy(path: &Path) -> Vec<TaskRecord> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    #[derive(Deserialize)]
    struct Legacy {
        state: String,
        seconds: f64,
    }
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .enumerate()
        .filter_map(|(index, line)| {
            let value: Legacy = serde_json::from_str(&line).ok()?;
            Some(TaskRecord {
                id: format!("legacy-{}", index + 1),
                run: format!("legacy/{index}"),
                title: String::new(),
                title_redacted: true,
                state: value.state,
                mode: "unknown".into(),
                started_at_ms: None,
                ended_at_ms: None,
                duration_ms: Some((value.seconds.max(0.0) * 1000.0).round() as u64),
                notes: Vec::new(),
                steps: Vec::new(),
            })
        })
        .collect()
}

fn describe_command(line: &str) -> (String, String, Option<String>) {
    match parse_line(line) {
        Ok(Line::Type { text }) => {
            let redacted = typed_length(&text);
            ("type [typed output]".into(), format!("Typed {redacted}"), Some(text))
        }
        Ok(Line::TypeElement { n, text }) => {
            let redacted = typed_length(&text);
            (
                format!("type #{n} [typed output]"),
                format!("Typed {redacted} into element {n}"),
                Some(text),
            )
        }
        _ => {
            let line = clean_text(line, MAX_STEP_CHARS);
            (line.clone(), line, None)
        }
    }
}

fn typed_length(value: &str) -> String {
    let count = value.chars().count();
    format!("[typed {count} {}]", if count == 1 { "char" } else { "chars" })
}

fn typed_request(title: &str) -> Option<TypedCandidate> {
    let trimmed = title.trim();
    let (verb, rest) = trimmed.split_once(char::is_whitespace)?;
    if !matches!(verb.to_ascii_lowercase().as_str(), "type" | "write") {
        return None;
    }
    let mut value = rest.trim().to_string();
    if value.len() >= 2 {
        let chars: Vec<char> = value.chars().collect();
        let first = chars.first().copied()?;
        let last = chars.last().copied()?;
        if matches!(first, '"' | '\'' | '“' | '‘') && matches!(last, '"' | '\'' | '”' | '’') {
            value = chars[1..chars.len() - 1].iter().collect();
        }
    }
    Some(TypedCandidate {
        redacted: format!("{verb} {}", typed_length(&value)),
        raw: value,
    })
}

fn scrub_secrets(text: &str, secrets: Option<&Vec<String>>) -> String {
    let mut scrubbed = text.to_string();
    if let Some(secrets) = secrets {
        for secret in secrets {
            if !secret.is_empty() {
                scrubbed = scrubbed.replace(secret, &typed_length(secret));
            }
        }
    }
    scrubbed
}

fn clean_text(text: &str, max: usize) -> String {
    text.chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn task_id_key(task: &TaskId) -> String {
    match task {
        TaskId::Int(value) => value.to_string(),
        TaskId::Str(value) => value.clone(),
    }
}

fn session_belongs(run: &str, session: &str) -> bool {
    run.strip_prefix(session).is_some_and(|rest| rest.starts_with('/'))
}

fn apply_clocks(step: &mut HistoryStep, report: &ClockReport) {
    step.clocks = StepClocks {
        see: report.obs,
        send: report.net,
        think: report.inf,
        act: report.disp,
        app: report.app,
        check: report.fb,
    };
}

fn finite_duration(value: Option<f64>) -> Option<f64> {
    value.filter(|duration| duration.is_finite() && *duration >= 0.0)
}

fn sanitize_records(records: Vec<TaskRecord>) -> Vec<TaskRecord> {
    let mut ids = HashSet::new();
    let mut records = records
        .into_iter()
        .map(|mut task| {
            if task.id.is_empty() || !ids.insert(task.id.clone()) {
                task.id = new_record_id(0);
                ids.insert(task.id.clone());
            }
            task.id = clean_text(&task.id, 200);
            task.run = clean_text(&task.run, 300);
            task.title = clean_text(&task.title, MAX_TITLE_CHARS);
            task.notes = task
                .notes
                .into_iter()
                .take(MAX_NOTES)
                .map(|note| clean_text(&note, MAX_NOTE_CHARS))
                .collect();
            task.steps.truncate(MAX_STEPS);
            for step in &mut task.steps {
                step.id = clean_text(&step.id, 200);
                step.line = clean_text(&step.line, MAX_STEP_CHARS);
                step.text = clean_text(&step.text, MAX_STEP_CHARS);
                step.via = clean_text(&step.via, 120);
                step.waited_ms = finite_duration(step.waited_ms);
                step.clocks = StepClocks {
                    see: finite_duration(step.clocks.see),
                    send: finite_duration(step.clocks.send),
                    think: finite_duration(step.clocks.think),
                    act: finite_duration(step.clocks.act),
                    app: finite_duration(step.clocks.app),
                    check: finite_duration(step.clocks.check),
                };
            }
            task
        })
        .collect::<Vec<_>>();
    retain_records(&records, None)
}

fn retain_records(records: &[TaskRecord], current_session: Option<&str>) -> Vec<TaskRecord> {
    let mut finished = 0usize;
    records
        .iter()
        .filter(|task| {
            let current = current_session.is_some_and(|session| {
                matches!(task.state.as_str(), "active" | "queued") && session_belongs(&task.run, session)
            });
            if current {
                return true;
            }
            finished += 1;
            finished <= RETAIN_RECORDS
        })
        .cloned()
        .collect()
}

fn new_record_id(_now_ms: u64) -> String {
    let source = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        source,
        NEXT_RECORD.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
    use windows::core::PCWSTR;

    if !destination.exists() {
        return fs::rename(source, destination).map_err(|error| error.to_string());
    }
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>()
    };
    let destination = wide(destination);
    let source = wide(source);
    unsafe {
        ReplaceFileW(
            PCWSTR(destination.as_ptr()),
            PCWSTR(source.as_ptr()),
            None,
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    }
    .map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    fs::rename(source, destination).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_protocol::{Commands, WireCommand};

    fn temp(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "freefall-history-{}-{}-{}",
            name,
            std::process::id(),
            new_record_id(0)
        ));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn command(id: &str, line: &str) -> HostEvent {
        HostEvent::Commands(Commands {
            cmds: vec![WireCommand {
                cmd_id: id.into(),
                line: line.into(),
                seq: None,
                frame_seq: None,
                mode: None,
                target: None,
                element: None,
                confirmed: None,
                image: None,
                ax_only: None,
            }],
            frame_seq: None,
            turn: None,
        })
    }

    fn task(id: i64, state: &str, title: &str, notes: Vec<&str>) -> HostEvent {
        HostEvent::Task {
            task_id: TaskId::Int(id),
            state: state.into(),
            title: title.into(),
            notes: notes.into_iter().map(str::to_string).collect(),
            origin: None,
        }
    }

    #[test]
    fn out_of_order_events_join_by_session_and_command_id() {
        let mut recorder = HistoryRecorder::from_records(Vec::new(), "dry-run");
        recorder.connected("a");
        recorder.apply(
            HostEvent::Clock(ClockReport {
                cmd_id: "c1".into(),
                obs: Some(2.0),
                net: Some(3.0),
                inf: Some(5.0),
                line: None,
                disp: Some(7.0),
                app: Some(11.0),
                fb: Some(13.0),
            }),
            100,
        );
        recorder.apply(command("c1", "click 10 20"), 100);
        recorder.apply(
            HostEvent::CommandResult(CommandResult {
                cmd_id: "c1".into(),
                ok: true,
                at: 101.0,
                error: None,
                observed: None,
            }),
            101,
        );
        recorder.apply(task(1, "active", "click", vec![]), 100);
        recorder.apply(task(1, "done", "click", vec![]), 120);
        let record = &recorder.records()[0];
        assert_eq!(record.steps.len(), 1);
        assert_eq!(record.steps[0].status, StepStatus::Done);
        assert_eq!(record.steps[0].clocks.total_ms(), 41.0);

        recorder.connected("b");
        recorder.apply(task(1, "active", "other session", vec![]), 200);
        assert_eq!(recorder.records().iter().filter(|task| task.run == "a/1").count(), 1);
        assert_eq!(recorder.records().iter().filter(|task| task.run == "b/1").count(), 1);
    }

    #[test]
    fn duplicate_deliveries_update_one_step_and_confirmation_is_part_of_act() {
        let mut recorder = HistoryRecorder::from_records(Vec::new(), "drive");
        recorder.connected("s");
        recorder.apply(task(4, "active", "send", vec![]), 10);
        recorder.apply(command("c", "click 1 2"), 20);
        recorder.apply(
            HostEvent::Confirm {
                id: "confirm".into(),
                cmd_id: Some("c".into()),
                summary: "send".into(),
                countdown_s: 5.0,
            },
            20,
        );
        recorder.finish_confirmation("confirm", 1_520);
        recorder.apply(command("c", "click 1 2"), 25);
        let step = &recorder.records()[0].steps[0];
        assert_eq!(recorder.records()[0].steps.len(), 1);
        assert_eq!(step.waited_ms, Some(1_500.0));
    }

    #[test]
    fn late_result_and_clock_from_an_old_session_cannot_attach_to_a_new_session() {
        let mut recorder = HistoryRecorder::from_records(Vec::new(), "drive");
        recorder.connected("a");
        recorder.apply(
            HostEvent::CommandResult(CommandResult {
                cmd_id: "shared".into(),
                ok: false,
                at: 1.0,
                error: Some("old session".into()),
                observed: None,
            }),
            1,
        );
        recorder.apply(
            HostEvent::Clock(ClockReport {
                cmd_id: "shared".into(),
                obs: Some(99.0),
                net: None,
                inf: None,
                line: None,
                disp: None,
                app: None,
                fb: None,
            }),
            1,
        );
        recorder.connected("b");
        recorder.apply(task(1, "active", "new session", vec![]), 2);
        recorder.apply(command("shared", "click 1 2"), 2);
        let new_step = &recorder.records()[0].steps[0];
        assert_eq!(new_step.status, StepStatus::Waiting);
        assert_eq!(new_step.clocks.see, None);
        recorder.apply(
            HostEvent::CommandResult(CommandResult {
                cmd_id: "shared".into(),
                ok: true,
                at: 2.0,
                error: None,
                observed: None,
            }),
            3,
        );
        assert_eq!(recorder.records()[0].steps[0].status, StepStatus::Done);
        assert_eq!(recorder.records()[0].steps[0].clocks.see, None);
    }

    #[test]
    fn typed_values_never_reach_records_steps_notes_or_replay() {
        let secret = "SENTINEL-very-private";
        let mut recorder = HistoryRecorder::from_records(Vec::new(), "drive");
        recorder.connected("s");
        recorder.apply(task(1, "active", &format!("type \"{secret}\""), vec![]), 1);
        recorder.apply(command("c", &format!("type \"{secret}\"")), 2);
        recorder.apply(
            task(
                1,
                "done",
                &format!("type \"{secret}\""),
                vec![&format!("completed by typing {secret}")],
            ),
            3,
        );
        let text = serde_json::to_string(&recorder.records_for_disk()).unwrap();
        assert!(!text.contains(secret), "{text}");
        assert!(text.contains("[typed "));
        let record = &recorder.records()[0];
        assert!(record.title_redacted);
        assert!(recorder.replay_request(&record.id).is_err());
    }

    #[test]
    fn a_command_that_precedes_its_task_still_scrubs_title_and_notes() {
        let secret = "SENTINEL-command-before-task";
        let mut recorder = HistoryRecorder::from_records(Vec::new(), "drive");
        recorder.connected("s");
        recorder.apply(command("c", &format!("type \"{secret}\"")), 1);
        recorder.apply(
            task(
                1,
                "active",
                &format!("type \"{secret}\""),
                vec![&format!("the user typed {secret}")],
            ),
            2,
        );
        let record = &recorder.records()[0];
        assert_eq!(record.steps.len(), 1);
        assert!(record.title_redacted);
        assert_eq!(record.title, format!("type {}", typed_length(secret)));
        assert!(!record.notes[0].contains(secret));
        let stored = serde_json::to_string(&recorder.records_for_disk()).unwrap();
        assert!(!stored.contains(secret), "{stored}");
    }

    #[test]
    fn confirmation_that_precedes_the_command_is_kept_as_wait_not_act() {
        let mut recorder = HistoryRecorder::from_records(Vec::new(), "drive");
        recorder.connected("s");
        recorder.apply(task(1, "active", "confirm me", vec![]), 1);
        recorder.apply(
            HostEvent::Confirm {
                id: "confirm".into(),
                cmd_id: Some("c".into()),
                summary: "send".into(),
                countdown_s: 5.0,
            },
            10,
        );
        recorder.finish_confirmation("confirm", 510);
        recorder.apply(command("c", "click 1 2"), 511);
        recorder.apply(
            HostEvent::Clock(ClockReport {
                cmd_id: "c".into(),
                obs: Some(2.0),
                net: Some(3.0),
                inf: Some(5.0),
                line: None,
                disp: Some(7.0),
                app: Some(11.0),
                fb: Some(13.0),
            }),
            512,
        );
        let step = &recorder.records()[0].steps[0];
        assert_eq!(step.waited_ms, Some(500.0));
        assert_eq!(step.clocks.act, Some(7.0));
        assert_eq!(step.clocks.total_ms(), 41.0);
    }

    #[test]
    fn auto_timeout_confirmation_ends_when_the_command_or_result_arrives() {
        let mut recorder = HistoryRecorder::from_records(Vec::new(), "drive");
        recorder.connected("s");
        recorder.apply(task(1, "active", "auto timeout", vec![]), 1);
        recorder.apply(
            HostEvent::Confirm {
                id: "auto".into(),
                cmd_id: Some("c".into()),
                summary: "send".into(),
                countdown_s: 2.0,
            },
            10,
        );
        recorder.apply(command("c", "click 1 2"), 310);
        assert_eq!(recorder.records()[0].steps[0].waited_ms, Some(300.0));

        recorder.apply(
            HostEvent::Confirm {
                id: "orphan".into(),
                cmd_id: Some("never-ran".into()),
                summary: "send".into(),
                countdown_s: 2.0,
            },
            400,
        );
        recorder.apply(task(1, "stopped", "auto timeout", vec![]), 650);
        assert!(recorder.confirmations.is_empty());
        assert_eq!(
            recorder.waited_before_step.get(&("s".into(), "never-ran".into())),
            Some(&250.0)
        );
    }

    #[test]
    fn replay_is_explicitly_dry_run_and_never_memory() {
        let mut recorder = HistoryRecorder::from_records(Vec::new(), "drive");
        recorder.connected("s");
        recorder.apply(task(1, "active", "show settings", vec![]), 1);
        recorder.apply(task(1, "done", "show settings", vec![]), 2);
        let record = recorder.records()[0].clone();
        let replay = recorder.replay_request(&record.id).unwrap();
        assert_eq!(replay.mode, "dry-run");
        assert!(replay.replay);
        let input = replay.into_input();
        assert_eq!(input.replay, Some(true));
        assert_eq!(input.text, "show settings");
    }

    #[test]
    fn store_is_versioned_atomic_bounded_and_quarantines_corruption() {
        let dir = temp("store");
        let path = dir.join("history.json");
        let mut store = HistoryStore::new(&path);
        let records: Vec<_> = (0..205)
            .map(|index| TaskRecord {
                id: index.to_string(),
                run: format!("s/{index}"),
                title: format!("task {index}"),
                title_redacted: false,
                state: "done".into(),
                mode: "dry-run".into(),
                started_at_ms: Some(1),
                ended_at_ms: Some(2),
                duration_ms: Some(1),
                notes: Vec::new(),
                steps: Vec::new(),
            })
            .collect();
        store.save(retain_records(&records, None)).unwrap();
        let loaded = store.load(0);
        assert_eq!(loaded.records.len(), 200);
        assert_eq!(
            serde_json::from_slice::<HistoryFile>(&fs::read(&path).unwrap())
                .unwrap()
                .version,
            SCHEMA_VERSION
        );

        fs::write(&path, b"not json").unwrap();
        let recovered = store.load(55);
        assert!(recovered.records.is_empty());
        assert!(recovered.warning.is_some());
        assert!(!path.exists());
        assert!(dir.join("history.corrupt-55").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_records_import_only_known_fields() {
        let dir = temp("legacy");
        fs::write(
            dir.join("windows-history.jsonl"),
            "{\"state\":\"done\",\"seconds\":1.5}\n{\"state\":\"stopped\",\"seconds\":0.2}\n",
        )
        .unwrap();
        let mut store = HistoryStore::new(dir.join("history.json"));
        let loaded = store.load(9);
        assert_eq!(loaded.migrated_legacy, 2);
        assert_eq!(loaded.records[0].duration_ms, Some(1500));
        assert!(loaded.records[0].steps.is_empty());
        assert_eq!(loaded.records[0].started_at_ms, None);
        assert!(loaded.records[0].title_redacted);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loaded_records_are_bounded_and_non_finite_clocks_are_removed() {
        let dir = temp("sanitize");
        let path = dir.join("history.json");
        let mut record = TaskRecord {
            id: "duplicate".into(),
            run: "s/1".into(),
            title: "x".repeat(MAX_TITLE_CHARS + 20),
            title_redacted: false,
            state: "done".into(),
            mode: "dry-run".into(),
            started_at_ms: Some(1),
            ended_at_ms: Some(2),
            duration_ms: Some(1),
            notes: vec!["n".repeat(MAX_NOTE_CHARS + 20); MAX_NOTES + 2],
            steps: (0..MAX_STEPS + 2)
                .map(|_| HistoryStep {
                    id: "c".into(),
                    line: "l".into(),
                    text: "t".into(),
                    status: StepStatus::Done,
                    ok: true,
                    via: String::new(),
                    clocks: StepClocks {
                        see: Some(f64::NAN),
                        send: Some(-1.0),
                        think: Some(1.0),
                        act: None,
                        app: None,
                        check: Some(f64::INFINITY),
                    },
                    waited_ms: Some(f64::NAN),
                })
                .collect(),
        };
        let duplicate = record.clone();
        HistoryStore::new(&path).save(vec![record.clone(), duplicate]).unwrap();
        let mut store = HistoryStore::new(&path);
        let loaded = store.load(1);
        assert_ne!(loaded.records[0].id, loaded.records[1].id);
        assert_eq!(loaded.records[0].title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(loaded.records[0].notes.len(), MAX_NOTES);
        assert_eq!(loaded.records[0].steps.len(), MAX_STEPS);
        assert_eq!(loaded.records[0].steps[0].clocks.see, None);
        assert_eq!(loaded.records[0].steps[0].clocks.send, None);
        assert_eq!(loaded.records[0].steps[0].clocks.think, Some(1.0));
        assert_eq!(loaded.records[0].steps[0].waited_ms, None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loading_enforces_the_same_two_hundred_record_limit_as_saving() {
        let dir = temp("load-limit");
        let path = dir.join("history.json");
        let records = (0..205)
            .map(|index| TaskRecord {
                id: format!("id-{index}"),
                run: format!("s/{index}"),
                title: format!("task {index}"),
                title_redacted: false,
                state: "done".into(),
                mode: "dry-run".into(),
                started_at_ms: Some(1),
                ended_at_ms: Some(2),
                duration_ms: Some(1),
                notes: Vec::new(),
                steps: Vec::new(),
            })
            .collect();
        fs::write(
            &path,
            serde_json::to_vec(&HistoryFile {
                version: SCHEMA_VERSION,
                records,
            })
            .unwrap(),
        )
        .unwrap();
        let mut store = HistoryStore::new(&path);
        assert_eq!(store.load(1).records.len(), RETAIN_RECORDS);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loading_and_searching_a_full_history_stays_within_the_release_budget() {
        let dir = temp("performance");
        let path = dir.join("history.json");
        let records = (0..RETAIN_RECORDS)
            .map(|index| TaskRecord {
                id: format!("perf-{index}"),
                run: format!("session/{index}"),
                title: format!("history task {index}"),
                title_redacted: false,
                state: "done".into(),
                mode: "dry-run".into(),
                started_at_ms: Some(index as u64 * 1_000),
                ended_at_ms: Some(index as u64 * 1_000 + 900),
                duration_ms: Some(900),
                notes: Vec::new(),
                steps: (0..40)
                    .map(|step| HistoryStep {
                        id: format!("command-{step}"),
                        line: "click at 100, 200".into(),
                        text: "Click the visible control".into(),
                        status: StepStatus::Done,
                        ok: true,
                        via: String::new(),
                        clocks: StepClocks {
                            see: Some(10.0),
                            send: Some(12.0),
                            think: Some(20.0),
                            act: Some(30.0),
                            app: Some(40.0),
                            check: Some(15.0),
                        },
                        waited_ms: None,
                    })
                    .collect(),
            })
            .collect();
        fs::write(
            &path,
            serde_json::to_vec(&HistoryFile {
                version: SCHEMA_VERSION,
                records,
            })
            .unwrap(),
        )
        .unwrap();
        let bytes = fs::metadata(&path).unwrap().len();
        let started = std::time::Instant::now();
        let mut store = HistoryStore::new(&path);
        let loaded = store.load(1);
        assert_eq!(loaded.records.len(), RETAIN_RECORDS);
        let recorder = HistoryRecorder::from_records(loaded.records, "dry-run");
        assert_eq!(recorder.search("history task 199").len(), 1);
        assert!(recorder.search("").len() >= RETAIN_RECORDS);
        let log = recorder.redacted_log("perf-199").unwrap();
        let elapsed = started.elapsed();
        assert!(log.contains("click at 100, 200"));
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "200-record history load/search/log took {elapsed:?} for {bytes} bytes"
        );
        eprintln!(
            "history performance passed: records={} steps_each=40 bytes={bytes} elapsed_ms={}",
            RETAIN_RECORDS,
            elapsed.as_millis()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unsupported_schema_is_never_overwritten_by_a_later_save() {
        let dir = temp("unsupported-schema");
        let path = dir.join("history.json");
        let original = br#"{"version":999,"records":[],"future":"keep-me"}"#;
        fs::write(&path, original).unwrap();
        let mut store = HistoryStore::new(&path);
        let loaded = store.load(1);
        assert!(loaded.warning.is_some());
        assert!(store.save(Vec::new()).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::remove_dir_all(dir).unwrap();
    }
}
