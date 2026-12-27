//! Classifies runtime model-provider failures into bounded, recovery-oriented
//! states. The classifier reads the brain's redacted error text but the state
//! exposed to the UI carries only a category and recovery flags; it never
//! contains raw provider payloads or key material.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderIssue {
    MissingKey,
    InvalidKey,
    QuotaExhausted,
    RateLimited,
    ModelUnavailable,
    ServiceUnavailable,
    Network,
}

impl ProviderIssue {
    pub fn kind(self) -> &'static str {
        match self {
            Self::MissingKey => "missingKey",
            Self::InvalidKey => "invalidKey",
            Self::QuotaExhausted => "quotaExhausted",
            Self::RateLimited => "rateLimited",
            Self::ModelUnavailable => "modelUnavailable",
            Self::ServiceUnavailable => "serviceUnavailable",
            Self::Network => "network",
        }
    }

    /// Only transient failures are safe to retry automatically. A rejected key,
    /// exhausted quota, or a missing model needs a configuration change first.
    pub fn retryable(self) -> bool {
        matches!(self, Self::RateLimited | Self::ServiceUnavailable | Self::Network)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHealthUi {
    pub kind: String,
    pub retryable: bool,
    pub can_open_settings: bool,
    pub sequence: u64,
}

impl ProviderHealthUi {
    pub fn from_issue(issue: ProviderIssue, sequence: u64) -> Self {
        Self {
            kind: issue.kind().to_string(),
            retryable: issue.retryable(),
            can_open_settings: true,
            sequence,
        }
    }
}

/// Longest prefix of an error message inspected. The brain already bounds
/// error text, and this keeps classification cheap even if it does not.
const SCAN_LIMIT: usize = 8_192;

/// Maps a brain error code and message to a provider issue, or `None` when the
/// text does not describe a model-provider failure (for example a task,
/// capture, or permission error).
pub fn classify(code: &str, message: &str) -> Option<ProviderIssue> {
    let mut end = SCAN_LIMIT.min(message.len());
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    let text = message[..end].to_ascii_lowercase();
    let code = code.to_ascii_lowercase();

    if code == "missing_key"
        || text.contains("no key for ")
        || text.contains("missing api key")
        || text.contains("api key is not configured")
        || (text.contains("no ") && text.contains("api key"))
    {
        return Some(ProviderIssue::MissingKey);
    }

    if text.contains("invalid_api_key")
        || text.contains("incorrect api key")
        || text.contains("invalid api key")
        || text.contains("api key not valid")
        || text.contains("authentication_error")
        || text.contains("re-enter the key")
        || text.contains("http 401")
        || text.contains("http 403")
        || text.contains("unauthorized")
    {
        return Some(ProviderIssue::InvalidKey);
    }

    if text.contains("insufficient_quota")
        || text.contains("quota exceeded")
        || text.contains("exceeded your current quota")
        || text.contains("quota_exceeded")
        || text.contains("credit balance is too low")
    {
        return Some(ProviderIssue::QuotaExhausted);
    }

    if text.contains("rate_limit")
        || text.contains("rate limit")
        || text.contains("too many requests")
        || text.contains("resource_exhausted")
        || text.contains("http 429")
    {
        return Some(ProviderIssue::RateLimited);
    }

    if text.contains("model_not_found")
        || text.contains("model not found")
        || text.contains("no such model")
        || text.contains("model is not supported")
        || text.contains("model does not exist")
        || text.contains("unknown model")
        || text.contains("invalid model")
        || text.contains("model is not available")
        || (text.contains("http 404") && text.contains("model"))
    {
        return Some(ProviderIssue::ModelUnavailable);
    }

    if text.contains("http 500")
        || text.contains("http 502")
        || text.contains("http 503")
        || text.contains("http 504")
        || text.contains("internal server error")
        || text.contains("bad gateway")
        || text.contains("service unavailable")
        || text.contains("gateway timeout")
        || text.contains("temporarily unavailable")
        || text.contains("overloaded")
        || text.contains("try again in a minute")
    {
        return Some(ProviderIssue::ServiceUnavailable);
    }

    if text.contains("check your connection or proxy")
        || text.contains("connection refused")
        || text.contains("connection reset")
        || text.contains("connecterror")
        || text.contains("failed to connect")
        || text.contains("name or service not known")
        || text.contains("no route to host")
        || text.contains("network is unreachable")
        || text.contains("tls handshake")
        || text.contains("certificate verify failed")
        || (text.contains("timed out") && !text.contains("task exceeded"))
    {
        return Some(ProviderIssue::Network);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_key_texts_map_to_missing_key() {
        assert_eq!(
            classify("missing_key", "No key for openrouter."),
            Some(ProviderIssue::MissingKey)
        );
        assert_eq!(
            classify("error", "no OpenAI API key (set OPENAI_API_KEY)"),
            Some(ProviderIssue::MissingKey)
        );
        assert_eq!(
            classify("error", "no Gemini API key (set GEMINI_API_KEY)"),
            Some(ProviderIssue::MissingKey)
        );
    }

    #[test]
    fn rejected_credentials_map_to_invalid_key() {
        assert_eq!(
            classify(
                "error",
                "Re-enter the key in Settings > Models (the model call failed: HTTP 401 from api.openai.com: Incorrect API key provided (invalid_api_key))"
            ),
            Some(ProviderIssue::InvalidKey)
        );
        assert_eq!(
            classify("error", "Anthropic error: authentication_error"),
            Some(ProviderIssue::InvalidKey)
        );
        assert_eq!(
            classify(
                "error",
                "HTTP 403 from generativelanguage.googleapis.com: permission denied"
            ),
            Some(ProviderIssue::InvalidKey)
        );
    }

    #[test]
    fn quota_is_distinct_from_rate_limiting() {
        assert_eq!(
            classify(
                "error",
                "HTTP 429 from api.openai.com: You exceeded your current quota (insufficient_quota)"
            ),
            Some(ProviderIssue::QuotaExhausted)
        );
        assert_eq!(
            classify(
                "error",
                "Wait a minute or pick another model. (HTTP 429 too many requests)"
            ),
            Some(ProviderIssue::RateLimited)
        );
    }

    #[test]
    fn missing_model_and_temporary_service_errors_are_separated() {
        assert_eq!(
            classify(
                "error",
                "HTTP 404 from api.openai.com: The model `gpt-9` does not exist (model_not_found)"
            ),
            Some(ProviderIssue::ModelUnavailable)
        );
        assert_eq!(
            classify("error", "HTTP 503 from api.openai.com: service unavailable"),
            Some(ProviderIssue::ServiceUnavailable)
        );
        assert_eq!(
            classify("error", "Anthropic error: overloaded_error"),
            Some(ProviderIssue::ServiceUnavailable)
        );
    }

    #[test]
    fn transport_failures_map_to_network() {
        assert_eq!(
            classify(
                "error",
                "Check your connection or proxy, then try again. (the model call failed: ConnectError)"
            ),
            Some(ProviderIssue::Network)
        );
        assert_eq!(
            classify("error", "OpenAI Responses request timed out"),
            Some(ProviderIssue::Network)
        );
    }

    #[test]
    fn non_provider_failures_are_not_classified() {
        assert_eq!(classify("task", "Task exceeded its time limit"), None);
        assert_eq!(classify("audio", "No speech heard"), None);
        assert_eq!(classify("insert", "Insert did not run"), None);
    }

    #[test]
    fn retry_is_limited_to_transient_failures() {
        assert!(ProviderIssue::RateLimited.retryable());
        assert!(ProviderIssue::ServiceUnavailable.retryable());
        assert!(ProviderIssue::Network.retryable());
        assert!(!ProviderIssue::InvalidKey.retryable());
        assert!(!ProviderIssue::MissingKey.retryable());
        assert!(!ProviderIssue::QuotaExhausted.retryable());
        assert!(!ProviderIssue::ModelUnavailable.retryable());
    }

    #[test]
    fn ui_state_never_contains_the_raw_provider_text() {
        let secret = "sk-live-SENTINEL-raw-provider-body";
        let issue = classify(
            "error",
            &format!("HTTP 401 from api.openai.com: Incorrect API key {secret}"),
        )
        .unwrap();
        let ui = ProviderHealthUi::from_issue(issue, 7);
        let json = serde_json::to_string(&ui).unwrap();
        assert!(!json.contains(secret));
        assert!(!json.contains("api.openai.com"));
        assert!(json.contains("\"kind\":\"invalidKey\""));
        assert!(json.contains("\"sequence\":7"));
    }

    #[test]
    fn inspect_only_a_bounded_prefix() {
        let padding = "x".repeat(SCAN_LIMIT + 32);
        let text = format!("{padding} HTTP 401 invalid_api_key");
        assert_eq!(classify("error", &text), None);
    }
}
