use serde::{Deserialize, Serialize};

const MAX_TASK_TEXT: usize = 4000;
const DEMO_PROVIDER: &str = "demo";
const DEMO_MODEL: &str = "demo";
/// The instant first task, like the Mac client's `instantDemoText`: the brain
/// matches it before any model call, so it works with no key and no network.
pub const INSTANT_DEMO_TEXT: &str = "scroll down";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DemoMode {
    DryRun,
    Guide,
}

impl DemoMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DryRun => "dry-run",
            Self::Guide => "guide",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DemoFirstTask {
    pub provider: String,
    pub model: String,
    pub mode: DemoMode,
    pub text: String,
    pub live_allowed: bool,
    pub drive_allowed: bool,
    pub cloud_allowed: bool,
}

pub fn prepare_first_task(
    mode: &str,
    text: &str,
    live_requested: bool,
    _drive_consented: bool,
) -> Result<DemoFirstTask, String> {
    let mode = match mode.trim().to_ascii_lowercase().as_str() {
        "" | "dry-run" | "dry_run" => DemoMode::DryRun,
        "guide" => DemoMode::Guide,
        "drive" | "background" => {
            return Err("Demo is offline and cannot run Drive or Background".into());
        }
        _ => return Err("unknown work mode".into()),
    };
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_TASK_TEXT || text.chars().any(char::is_control) {
        return Err("Demo task text must be 1..4000 visible characters".into());
    }
    if live_requested {
        return Err("Demo is offline and cannot start Live".into());
    }
    Ok(DemoFirstTask {
        provider: DEMO_PROVIDER.into(),
        model: DEMO_MODEL.into(),
        mode,
        text: text.into(),
        live_allowed: false,
        drive_allowed: false,
        cloud_allowed: false,
    })
}

pub fn demo_gates(provider: &str, mode: &str, live: bool) -> (bool, bool) {
    let is_demo = matches!(provider, "demo" | "fake" | "fake_demo");
    let allowed_mode = matches!(mode, "dry-run" | "guide");
    (!is_demo || !live, !is_demo || (allowed_mode && !live))
}

/// The instant Demo first task: one scripted command, no model, no network.
pub fn prepare_instant_first_task(mode: &str) -> Result<DemoFirstTask, String> {
    prepare_first_task(mode, INSTANT_DEMO_TEXT, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_first_task_is_offline_dry_run_or_guide_only() {
        let task = prepare_first_task("guide", "点一下按钮", false, true).unwrap();
        assert_eq!(task.provider, "demo");
        assert_eq!(task.mode, DemoMode::Guide);
        assert!(!task.live_allowed && !task.drive_allowed && !task.cloud_allowed);
        assert!(prepare_first_task("drive", "打开微信", false, true).is_err());
        assert!(prepare_first_task("dry-run", "打开微信", true, false).is_err());
        assert!(prepare_first_task("dry-run", "   ", false, false).is_err());
    }

    #[test]
    fn demo_gates_reject_live_and_drive() {
        assert_eq!(demo_gates("demo", "dry-run", false), (true, true));
        assert_eq!(demo_gates("demo", "guide", false), (true, true));
        assert_eq!(demo_gates("demo", "drive", false), (true, false));
        assert_eq!(demo_gates("demo", "guide", true), (false, false));
        assert_eq!(demo_gates("openrouter", "drive", true), (true, true));
    }
}
