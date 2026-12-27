use std::path::Path;

#[derive(Debug, Clone)]
pub struct ReportFacts<'a> {
    pub app_version: &'a str,
    pub windows_version: &'a str,
    pub webview2_version: Option<&'a str>,
    pub mode: &'a str,
    pub capture: &'a str,
    pub connected: bool,
    pub planner_provider: &'a str,
    pub planner_model: &'a str,
    pub planner_key: &'a str,
    pub live_provider: &'a str,
    pub live_key: &'a str,
    pub features: String,
    pub tray_ready: bool,
    pub overlay_ready: bool,
    pub hotkey_ready: bool,
    pub audio_ready: bool,
    pub tasks_recorded: usize,
}

const MAX_LINES: usize = 60;
const MAX_LINE_CHARS: usize = 260;

pub fn render(facts: &ReportFacts<'_>, log_text: &str) -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let clean = |value: &str| scrub(value, &home);
    let mut lines = vec![
        "Freefall diagnostics (no keys, task text, screen frames, or transcripts)".into(),
        format!("App: {}", clean(facts.app_version)),
        format!("Windows: {}", clean(facts.windows_version)),
        format!("WebView2: {}", clean(facts.webview2_version.unwrap_or("not detected"))),
        format!(
            "Session: {}, capture: {}, connected: {}",
            clean(facts.mode),
            clean(facts.capture),
            yes_no(facts.connected)
        ),
        format!(
            "Planner: {} / {} (key: {})",
            clean(facts.planner_provider),
            clean(facts.planner_model),
            clean(facts.planner_key)
        ),
        format!("Live: {} (key: {})", clean(facts.live_provider), clean(facts.live_key)),
        format!("Features: {}", clean(&facts.features)),
        format!(
            "Capabilities: tray={}, overlay={}, hotkey={}, audio={}",
            readiness(facts.tray_ready),
            readiness(facts.overlay_ready),
            readiness(facts.hotkey_ready),
            readiness(facts.audio_ready)
        ),
        format!("History: {} task records", facts.tasks_recorded),
        String::new(),
    ];

    let mut kept = Vec::new();
    let mut left_out = 0usize;
    for raw in log_text.lines() {
        let Some((timestamp, event, _detail)) = split_log_line(raw) else {
            left_out += 1;
            continue;
        };
        if !allowed_event(event) {
            left_out += 1;
            continue;
        }
        let timestamp = digits(timestamp);
        let mut line = format!("{} {}", timestamp, clean(event));
        if line.chars().count() > MAX_LINE_CHARS {
            line = line.chars().take(MAX_LINE_CHARS - 1).collect::<String>() + "…";
        }
        kept.push(line);
    }
    if kept.len() > MAX_LINES {
        left_out += kept.len() - MAX_LINES;
        kept = kept.split_off(kept.len() - MAX_LINES);
    }
    lines.push(format!(
        "Recent diagnostic events: {} kept, {} left out",
        kept.len(),
        left_out
    ));
    lines.extend(kept);
    lines.join("\n") + "\n"
}

fn split_log_line(line: &str) -> Option<(&str, &str, &str)> {
    let mut parts = line.splitn(3, '\t');
    Some((parts.next()?, parts.next()?, parts.next()?))
}

fn allowed_event(event: &str) -> bool {
    const EVENTS: &[&str] = &[
        "app_exit",
        "app_note_added",
        "app_notes_cleared",
        "app_notes_removed",
        "audio_start_failed",
        "audio_started",
        "audio_stopped",
        "brain_auto_start_disabled",
        "brain_ready",
        "brain_restart_for_keys",
        "brain_restart_manual",
        "brain_restart_manual_done",
        "brain_restart_manual_not_restarted",
        "brain_restart_manual_skipped",
        "brain_restart_skipped",
        "brain_settings_saved",
        "capture_gate",
        "capture_gate_stage",
        "confirm_countdown_sync_failed",
        "confirm_risky_apply_next_session",
        "consent_approved",
        "consent_denied",
        "consent_requested",
        "diagnostic_report_copied",
        "diagnostic_state",
        "disclosure_refresh_failed",
        "draw_event_failed",
        "features_refused",
        "hidden_probe_complete",
        "history_recovery",
        "interaction_gate",
        "lesson_step_restore_failed",
        "lesson_step_restored",
        "live_key_cleared",
        "live_key_reload_failed",
        "live_key_saved",
        "live_provider_selected",
        "memory_cleared",
        "memory_record_failed",
        "memory_sync_failed",
        "microphone_selection_saved",
        "model_key_cleared",
        "model_key_reload_failed",
        "model_key_saved",
        "model_reload_failed",
        "model_selected",
        "overlay_annotations_cleared_saved",
        "overlay_annotations_restored",
        "overlay_annotations_saved",
        "overlay_capture_error",
        "overlay_disabled",
        "overlay_local_action",
        "overlay_password_mask_failed",
        "overlay_password_mask_recovered",
        "poc_finish",
        "safety_settings_saved",
        "session_connected",
        "session_disconnected",
        "session_error",
        "speech_engine_unavailable",
        "startup_hidden",
        "startup_session_thread_failed",
        "tray_open",
        "tray_quit",
        "voice_audio_failed",
        "voice_capture_failed",
        "voice_dropped",
        "voice_end_failed",
        "voice_input_failed",
        "voice_pointer_failed",
        "voice_start_failed",
        "webview2_detected",
        "window_created",
        "window_error",
        "window_hidden",
    ];
    EVENTS.contains(&event)
}

fn digits(value: &str) -> String {
    value.chars().filter(char::is_ascii_digit).take(20).collect()
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn readiness(value: bool) -> &'static str {
    if value { "ready" } else { "not ready" }
}

fn scrub(value: &str, home: &str) -> String {
    let value = value.replace(['\r', '\n', '\t'], " ");
    let value = if !home.is_empty() {
        value.replace(home, "~")
    } else {
        value
    };
    let mut cleaned = String::new();
    let mut quoted = false;
    for character in value.chars() {
        if character == '"' {
            if !quoted {
                cleaned.push('"');
            }
            quoted = !quoted;
            if !quoted {
                cleaned.push('"');
            }
            continue;
        }
        if !quoted {
            cleaned.push(character);
        }
    }
    if quoted {
        cleaned.push('"');
    }
    let mut safe_words = Vec::new();
    for word in cleaned.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        let sensitive_name = ["password", "passcode", "secret", "token", "api_key", "apikey"]
            .iter()
            .any(|name| lower.contains(name));
        if sensitive_name || looks_secret(word) {
            safe_words.push("[redacted]".to_string());
        } else {
            safe_words.push(word.to_string());
        }
    }
    safe_words.join(" ").chars().take(180).collect()
}

fn looks_secret(word: &str) -> bool {
    let core = word.trim_matches(|character: char| !character.is_alphanumeric());
    core.chars().count() >= 20
        && core
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_./+=".contains(character))
        && core.chars().any(|character| character.is_ascii_digit())
        && core.chars().any(|character| character.is_ascii_alphabetic())
}

pub fn read_log(path: &Path) -> String {
    let Ok(metadata) = std::fs::metadata(path) else {
        return String::new();
    };
    if metadata.len() > 512 * 1024 {
        return String::new();
    }
    std::fs::read_to_string(path).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts<'a>(model: &'a str) -> ReportFacts<'a> {
        ReportFacts {
            app_version: "0.1.0",
            windows_version: "Windows 11 26100",
            webview2_version: Some("150.0"),
            mode: "dry-run",
            capture: "whole-screen",
            connected: true,
            planner_provider: "openrouter",
            planner_model: model,
            planner_key: "saved",
            live_provider: "gemini_live",
            live_key: "missing",
            features: "live_duplex=true".into(),
            tray_ready: true,
            overlay_ready: true,
            hotkey_ready: false,
            audio_ready: true,
            tasks_recorded: 2,
        }
    }

    #[test]
    fn keeps_allowlisted_events_and_removes_user_content_and_secret_shapes() {
        let secret = format!("sk-proj-{}", "a1".repeat(18));
        let log = format!(
            "1\tbrain_ready\turl=ws://127.0.0.1:8765; started_by_app=true\n\
             2\ttask_updated\tSENTINEL-task-title\n\
             3\twindow_error\tpath=\"C:\\\\Users\\\\Private Person\\\\file\"\n\
             4\tmodel_key_saved\tprovider=openrouter; value={secret}\n\
             5\tpoc_check_failed\tSENTINEL-untrusted-detail\n\
             6\tvoice_start_failed\tSENTINEL-allowed-event-detail\n"
        );
        let report = render(&facts(&secret), &log);
        assert!(report.contains("brain_ready"));
        assert!(report.contains("model_key_saved"));
        assert!(!report.contains("SENTINEL-task-title"));
        assert!(!report.contains("SENTINEL-untrusted-detail"));
        assert!(!report.contains("SENTINEL-allowed-event-detail"));
        assert!(!report.contains(&secret));
        assert!(!report.contains("Private Person"));
        assert!(report.contains("voice_start_failed"));
        assert!(report.contains("2 left out"));
    }

    #[test]
    fn report_is_bounded_and_never_carries_task_or_screen_fields() {
        let log = (0..200)
            .map(|index| format!("{index}\taudio_stopped\tcapture-and-render-released"))
            .collect::<Vec<_>>()
            .join("\n");
        let report = render(&facts("model-name"), &log);
        assert_eq!(report.matches(" audio_stopped").count(), MAX_LINES);
        assert!(report.contains("140 left out"));
        assert!(report.contains("no keys, task text, screen frames, or transcripts"));
    }
}
