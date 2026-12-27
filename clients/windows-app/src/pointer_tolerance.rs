use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::history::HistoryStore;

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 4096;
static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerTolerance {
    Sensitive,
    #[default]
    Standard,
    Assistive,
}

impl PointerTolerance {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "sensitive" => Self::Sensitive,
            "assistive" => Self::Assistive,
            _ => Self::Standard,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sensitive => "sensitive",
            Self::Standard => "standard",
            Self::Assistive => "assistive",
        }
    }

    pub fn move_threshold(self) -> usize {
        match self {
            Self::Sensitive => 2,
            Self::Standard | Self::Assistive => 3,
        }
    }

    pub fn move_window_s(self) -> f64 {
        match self {
            Self::Assistive => 0.5,
            Self::Sensitive | Self::Standard => 0.25,
        }
    }

    pub fn min_travel(self) -> f64 {
        match self {
            Self::Assistive => 48.0,
            Self::Sensitive | Self::Standard => 0.0,
        }
    }

    pub fn effective_for_mode(self, mode: &str) -> Self {
        if mode == "background" {
            Self::Standard
        } else {
            self
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PointerMotion {
    pub timestamp_s: f64,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TakeoverDecision {
    Ignore,
    Interrupt,
}

pub fn decide_motion(
    tolerance: PointerTolerance,
    mode: &str,
    history: &[PointerMotion],
    agent_busy: bool,
) -> TakeoverDecision {
    if !agent_busy {
        return TakeoverDecision::Ignore;
    }
    let effective = tolerance.effective_for_mode(mode);
    let cutoff = history.last().map(|last| last.timestamp_s - effective.move_window_s()).unwrap_or(0.0);
    let window: Vec<&PointerMotion> = history
        .iter()
        .filter(|motion| motion.timestamp_s >= cutoff)
        .collect();
    if window.len() < effective.move_threshold() {
        return TakeoverDecision::Ignore;
    }
    let Some(first) = window.first().and_then(|motion| motion.x.zip(motion.y)) else {
        return TakeoverDecision::Interrupt;
    };
    let Some(last) = window.last().and_then(|motion| motion.x.zip(motion.y)) else {
        return TakeoverDecision::Interrupt;
    };
    let travel = ((last.0 - first.0).powi(2) + (last.1 - first.1).powi(2)).sqrt();
    if effective.min_travel() > 0.0 && travel < effective.min_travel() {
        TakeoverDecision::Ignore
    } else {
        TakeoverDecision::Interrupt
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    version: u32,
    tolerance: PointerTolerance,
}

pub struct PointerToleranceStore {
    path: PathBuf,
    current: Mutex<PointerTolerance>,
}

impl PointerToleranceStore {
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("FREEFALL_POINTER_TOLERANCE_PATH") {
            return PathBuf::from(path);
        }
        HistoryStore::default_path().with_file_name("pointer-tolerance.json")
    }

    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let current = read(&path).unwrap_or_default();
        Self {
            path,
            current: Mutex::new(current),
        }
    }

    pub fn current(&self) -> PointerTolerance {
        *self.current.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn save(&self, tolerance: PointerTolerance) -> Result<PointerTolerance, String> {
        write(&self.path, tolerance)?;
        *self.current.lock().unwrap_or_else(|error| error.into_inner()) = tolerance;
        Ok(tolerance)
    }
}

fn read(path: &Path) -> Option<PointerTolerance> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (record.version == VERSION).then_some(record.tolerance)
}

fn write(path: &Path, tolerance: PointerTolerance) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| format!("could not create settings folder: {error}"))?;
    }
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        tolerance,
    })
    .map_err(|error| error.to_string())?;
    let temporary = path.with_file_name(format!(
        ".{}.tmp-{}-{}",
        path.file_name().and_then(|name| name.to_str()).unwrap_or("pointer.json"),
        std::process::id(),
        NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temporary, bytes).map_err(|error| format!("could not save pointer tolerance: {error}"))?;
    if path.exists() {
        if let Err(error) = fs::remove_file(path) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("could not replace pointer tolerance: {error}"));
        }
    }
    fs::rename(&temporary, path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("could not replace pointer tolerance: {error}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(timestamp_s: f64, x: f64, y: f64) -> PointerMotion {
        PointerMotion {
            timestamp_s,
            x: Some(x),
            y: Some(y),
        }
    }

    #[test]
    fn standard_requires_three_moves_in_a_quarter_second() {
        let two = vec![motion(0.0, 0.0, 0.0), motion(0.1, 10.0, 0.0)];
        assert_eq!(
            decide_motion(PointerTolerance::Standard, "drive", &two, true),
            TakeoverDecision::Ignore
        );
        let three = vec![motion(0.0, 0.0, 0.0), motion(0.1, 10.0, 0.0), motion(0.2, 20.0, 0.0)];
        assert_eq!(
            decide_motion(PointerTolerance::Standard, "drive", &three, true),
            TakeoverDecision::Interrupt
        );
    }

    #[test]
    fn sensitive_interrupts_on_two_moves() {
        let history = vec![motion(0.0, 0.0, 0.0), motion(0.1, 2.0, 0.0)];
        assert_eq!(
            decide_motion(PointerTolerance::Sensitive, "dry-run", &history, true),
            TakeoverDecision::Interrupt
        );
    }

    #[test]
    fn assistive_ignores_drift_but_interrupts_deliberate_motion() {
        let drift = vec![motion(0.0, 0.0, 0.0), motion(0.2, 2.0, 1.0), motion(0.4, 1.0, 2.0)];
        assert_eq!(
            decide_motion(PointerTolerance::Assistive, "drive", &drift, true),
            TakeoverDecision::Ignore
        );
        let deliberate = vec![motion(0.0, 0.0, 0.0), motion(0.2, 30.0, 0.0), motion(0.4, 60.0, 0.0)];
        assert_eq!(
            decide_motion(PointerTolerance::Assistive, "drive", &deliberate, true),
            TakeoverDecision::Interrupt
        );
    }

    #[test]
    fn background_always_uses_standard() {
        let history = vec![motion(0.0, 0.0, 0.0), motion(0.1, 2.0, 0.0)];
        assert_eq!(
            decide_motion(PointerTolerance::Sensitive, "background", &history, true),
            TakeoverDecision::Ignore
        );
    }

    #[test]
    fn store_persists_and_defaults_safely() {
        let path = std::env::temp_dir().join(format!(
            "freefall-pointer-{}-{}.json",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_file(&path);
        let store = PointerToleranceStore::load(&path);
        assert_eq!(store.current(), PointerTolerance::Standard);
        assert_eq!(store.save(PointerTolerance::Assistive).unwrap(), PointerTolerance::Assistive);
        assert_eq!(PointerToleranceStore::load(&path).current(), PointerTolerance::Assistive);
        let _ = fs::remove_file(&path);
    }
}
