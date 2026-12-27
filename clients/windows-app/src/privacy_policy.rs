use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureScope {
    Idle,
    WholeDesktop,
    SingleApp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyCapturePolicy {
    pub connected: bool,
    pub capture_active: bool,
    pub mode: String,
    pub capture_scope: CaptureScope,
    pub target_app: Option<String>,
    pub annotations_in_capture: bool,
    pub overlay_excluded: bool,
    pub password_manager_protection: bool,
}

impl PrivacyCapturePolicy {
    pub fn inspect(
        mode: Option<&str>,
        private_target: Option<&str>,
        connected: bool,
        capture_active: bool,
        model_sees_drawings: bool,
    ) -> Self {
        let target = private_target
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let capture_scope = if !connected {
            CaptureScope::Idle
        } else if target.is_some() {
            CaptureScope::SingleApp
        } else {
            CaptureScope::WholeDesktop
        };
        let annotations_in_capture = connected && model_sees_drawings && capture_scope != CaptureScope::SingleApp;
        Self {
            connected,
            capture_active: connected && capture_active,
            mode: mode.unwrap_or("idle").to_string(),
            capture_scope,
            target_app: target,
            annotations_in_capture,
            overlay_excluded: !annotations_in_capture,
            password_manager_protection: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_connection_has_no_capture_scope_and_excludes_the_overlay() {
        let policy = PrivacyCapturePolicy::inspect(None, None, false, false, true);
        assert_eq!(policy.capture_scope, CaptureScope::Idle);
        assert_eq!(policy.mode, "idle");
        assert!(policy.overlay_excluded);
        assert!(!policy.annotations_in_capture);
    }

    #[test]
    fn private_mode_forces_single_app_scope_and_never_captures_annotations() {
        let policy = PrivacyCapturePolicy::inspect(Some("background"), Some("outlook"), true, true, true);
        assert_eq!(policy.capture_scope, CaptureScope::SingleApp);
        assert_eq!(policy.target_app.as_deref(), Some("outlook"));
        assert!(policy.overlay_excluded);
        assert!(!policy.annotations_in_capture);
        assert!(policy.password_manager_protection);
    }

    #[test]
    fn whole_desktop_capture_only_includes_annotations_after_explicit_opt_in() {
        let included = PrivacyCapturePolicy::inspect(Some("guide"), None, true, true, true);
        assert_eq!(included.capture_scope, CaptureScope::WholeDesktop);
        assert!(included.annotations_in_capture);
        assert!(!included.overlay_excluded);

        let excluded = PrivacyCapturePolicy::inspect(Some("guide"), None, true, true, false);
        assert!(!excluded.annotations_in_capture);
        assert!(excluded.overlay_excluded);
    }
}
