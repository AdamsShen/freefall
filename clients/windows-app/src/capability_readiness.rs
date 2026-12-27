//! User-facing Windows capability checks used by System Status and by the
//! Drive preflight. The checks are side-effect free: they enumerate endpoints
//! and inspect support, but never open audio streams or capture pixels.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CapabilityState {
    Ready,
    NeedsAttention,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityCheck {
    pub id: &'static str,
    pub state: CapabilityState,
    pub reason: &'static str,
    pub count: Option<u32>,
}

impl CapabilityCheck {
    fn new(id: &'static str, state: CapabilityState, reason: &'static str) -> Self {
        Self {
            id,
            state,
            reason,
            count: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityReadinessUi {
    pub checks: Vec<CapabilityCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFacts {
    pub input_count: usize,
    pub output_count: usize,
    pub has_default_input: bool,
    pub has_default_output: bool,
    pub selected_input_available: bool,
    pub selected_input_missing: bool,
}

fn microphone_check(facts: &AudioFacts) -> CapabilityCheck {
    let (state, reason) = if facts.input_count == 0 {
        (CapabilityState::Unavailable, "noInput")
    } else if facts.selected_input_missing {
        (CapabilityState::NeedsAttention, "selectedMissing")
    } else if !facts.has_default_input && !facts.selected_input_available {
        (CapabilityState::NeedsAttention, "noDefaultInput")
    } else {
        (CapabilityState::Ready, "ready")
    };
    CapabilityCheck::new("microphone", state, reason)
}

fn speaker_check(facts: &AudioFacts) -> CapabilityCheck {
    let (state, reason) = if facts.output_count == 0 {
        (CapabilityState::Unavailable, "noOutput")
    } else if !facts.has_default_output {
        (CapabilityState::NeedsAttention, "noDefaultOutput")
    } else {
        (CapabilityState::Ready, "ready")
    };
    CapabilityCheck::new("speaker", state, reason)
}

fn input_check(foreground_elevated: bool, no_foreground_window: bool) -> CapabilityCheck {
    let (state, reason) = if no_foreground_window {
        (CapabilityState::Unavailable, "noInteractiveDesktop")
    } else if foreground_elevated {
        (CapabilityState::NeedsAttention, "elevatedForeground")
    } else {
        (CapabilityState::Ready, "ready")
    };
    CapabilityCheck::new("input", state, reason)
}

fn password_mask_check(health: Option<bool>) -> CapabilityCheck {
    let (state, reason) = match health {
        Some(true) => (CapabilityState::Ready, "ready"),
        Some(false) => (CapabilityState::Unavailable, "maskFailed"),
        None => (CapabilityState::Unavailable, "notStarted"),
    };
    CapabilityCheck::new("passwordMask", state, reason)
}

fn readiness(checks: Vec<CapabilityCheck>) -> CapabilityReadinessUi {
    CapabilityReadinessUi { checks }
}

/// The reasons are deliberately static codes. Raw Windows errors can include
/// paths or device names and are not needed to provide a recovery action.
#[cfg(windows)]
pub fn inspect() -> CapabilityReadinessUi {
    use freefall_windows::win::capture::{self, CaptureAvailability};
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let capture = match capture::availability() {
        CaptureAvailability::Ready { displays } => {
            let mut check = CapabilityCheck::new("capture", CapabilityState::Ready, "ready");
            check.count = Some(displays.min(u32::MAX as usize) as u32);
            check
        }
        CaptureAvailability::NoDesktopSession => {
            CapabilityCheck::new("capture", CapabilityState::Unavailable, "noDesktopSession")
        }
        CaptureAvailability::Unsupported => {
            CapabilityCheck::new("capture", CapabilityState::Unavailable, "unsupported")
        }
        CaptureAvailability::CheckFailed => {
            CapabilityCheck::new("capture", CapabilityState::Unavailable, "checkFailed")
        }
        CaptureAvailability::NoDisplay => CapabilityCheck::new("capture", CapabilityState::Unavailable, "noDisplay"),
    };

    let settings = crate::audio_win::microphone::MicrophoneSettings::load(
        crate::audio_win::microphone::MicrophoneSettings::default_path(),
    );
    let (microphone, speaker) = match crate::audio_win::endpoint_readiness(&settings) {
        Ok(report) => {
            let facts = AudioFacts {
                input_count: report.input_count,
                output_count: report.output_count,
                has_default_input: report.has_default_input,
                has_default_output: report.has_default_output,
                selected_input_available: report.selected_input_available,
                selected_input_missing: report.selected_input_missing,
            };
            (microphone_check(&facts), speaker_check(&facts))
        }
        Err(_) => (
            CapabilityCheck::new("microphone", CapabilityState::Unavailable, "checkFailed"),
            CapabilityCheck::new("speaker", CapabilityState::Unavailable, "checkFailed"),
        ),
    };

    // SAFETY: reading the current foreground window is a read-only query.
    let no_foreground_window = unsafe { GetForegroundWindow() }.0.is_null();
    let input = input_check(
        freefall_windows::win::probe::foreground_is_elevated(),
        no_foreground_window,
    );
    let password_mask = password_mask_check(crate::overlay_native::password_mask_health());

    readiness(vec![capture, microphone, speaker, input, password_mask])
}

#[cfg(not(windows))]
pub fn inspect() -> CapabilityReadinessUi {
    readiness(vec![
        CapabilityCheck::new("capture", CapabilityState::Unavailable, "unsupported"),
        CapabilityCheck::new("microphone", CapabilityState::Unavailable, "noInput"),
        CapabilityCheck::new("speaker", CapabilityState::Unavailable, "noOutput"),
        CapabilityCheck::new("input", CapabilityState::Unavailable, "noInteractiveDesktop"),
        CapabilityCheck::new("passwordMask", CapabilityState::Unavailable, "notStarted"),
    ])
}

pub fn drive_block_reason(readiness: &CapabilityReadinessUi) -> Option<&'static str> {
    let state = |id: &str| {
        readiness
            .checks
            .iter()
            .find(|check| check.id == id)
            .map(|check| check.state)
    };
    if state("capture") != Some(CapabilityState::Ready) {
        return Some(
            "Drive cannot start because screen capture is unavailable. Open System Status, resolve the capture requirement, and reconnect.",
        );
    }
    if state("input") != Some(CapabilityState::Ready) {
        return Some(
            "Drive cannot start because desktop input is unavailable. Open System Status, follow the input recovery step, and reconnect.",
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_states_distinguish_missing_hardware_from_fallback() {
        let missing = AudioFacts {
            input_count: 0,
            output_count: 1,
            has_default_input: false,
            has_default_output: true,
            selected_input_available: false,
            selected_input_missing: false,
        };
        assert_eq!(microphone_check(&missing).state, CapabilityState::Unavailable);
        assert_eq!(microphone_check(&missing).reason, "noInput");

        let fallback = AudioFacts {
            input_count: 1,
            has_default_input: true,
            selected_input_missing: true,
            ..missing
        };
        assert_eq!(microphone_check(&fallback).state, CapabilityState::NeedsAttention);
        assert_eq!(microphone_check(&fallback).reason, "selectedMissing");
    }

    #[test]
    fn speaker_states_require_an_active_output_and_default() {
        let ready = AudioFacts {
            input_count: 1,
            output_count: 2,
            has_default_input: true,
            has_default_output: true,
            selected_input_available: false,
            selected_input_missing: false,
        };
        assert_eq!(speaker_check(&ready).state, CapabilityState::Ready);

        let no_default = AudioFacts {
            has_default_output: false,
            ..ready
        };
        assert_eq!(speaker_check(&no_default).state, CapabilityState::NeedsAttention);
        assert_eq!(speaker_check(&no_default).reason, "noDefaultOutput");

        let none = AudioFacts {
            output_count: 0,
            ..no_default
        };
        assert_eq!(speaker_check(&none).state, CapabilityState::Unavailable);
        assert_eq!(speaker_check(&none).reason, "noOutput");
    }

    #[test]
    fn input_reports_secure_desktop_and_elevation_as_different_recoveries() {
        let secure = input_check(false, true);
        assert_eq!(secure.state, CapabilityState::Unavailable);
        assert_eq!(secure.reason, "noInteractiveDesktop");

        let elevated = input_check(true, false);
        assert_eq!(elevated.state, CapabilityState::NeedsAttention);
        assert_eq!(elevated.reason, "elevatedForeground");
        assert_eq!(input_check(false, false).state, CapabilityState::Ready);
    }

    #[test]
    fn password_mask_fails_closed_until_the_overlay_is_healthy() {
        assert_eq!(password_mask_check(Some(true)).state, CapabilityState::Ready);
        assert_eq!(password_mask_check(Some(false)).reason, "maskFailed");
        assert_eq!(password_mask_check(None).reason, "notStarted");
    }

    #[test]
    fn drive_requires_capture_and_input_but_not_a_microphone() {
        let ok = CapabilityCheck::new("capture", CapabilityState::Ready, "ready");
        let input = CapabilityCheck::new("input", CapabilityState::Ready, "ready");
        let microphone = CapabilityCheck::new("microphone", CapabilityState::Unavailable, "noInput");
        assert_eq!(
            drive_block_reason(&readiness(vec![ok.clone(), input.clone(), microphone])),
            None
        );

        let no_capture = CapabilityCheck::new("capture", CapabilityState::Unavailable, "unsupported");
        assert!(drive_block_reason(&readiness(vec![no_capture, input])).is_some());
    }

    #[test]
    fn readiness_serializes_only_bounded_codes_and_counts() {
        let mut capture = CapabilityCheck::new("capture", CapabilityState::Ready, "ready");
        capture.count = Some(2);
        let json = serde_json::to_string(&readiness(vec![capture])).unwrap();
        assert!(json.contains("\"id\":\"capture\""));
        assert!(json.contains("\"state\":\"ready\""));
        assert!(json.contains("\"count\":2"));
    }
}
