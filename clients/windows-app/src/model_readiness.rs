use std::collections::BTreeSet;
use std::io::{ErrorKind as IoErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde::Serialize;

const OLLAMA_ADDRESS: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 1)), 11434);
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_MODELS: usize = 500;
const MAX_MODEL_NAME_BYTES: usize = 256;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const IO_TIMEOUT: Duration = Duration::from_secs(3);

const VISION_HINTS: &[&str] = &[
    "qwen3-vl",
    "qwen2.5vl",
    "qwen3.5",
    "holo",
    "llava",
    "llama3.2-vision",
    "minicpm-v",
    "moondream",
    "gemma3",
    "granite3.2-vision",
    "mistral-small3",
    "-vl",
    "vision",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OllamaErrorKind {
    InvalidEndpoint,
    ConnectFailed,
    Timeout,
    IoFailed,
    ResponseTooLarge,
    MalformedHttp,
    RedirectNotAllowed,
    UnexpectedStatus,
    InvalidJson,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaDiscovery {
    pub available: bool,
    pub models: Vec<String>,
    pub vision_models: Vec<String>,
    pub error_kind: Option<OllamaErrorKind>,
}

impl OllamaDiscovery {
    fn unavailable(error_kind: OllamaErrorKind) -> Self {
        Self {
            available: false,
            models: Vec::new(),
            vision_models: Vec::new(),
            error_kind: Some(error_kind),
        }
    }

    fn available(models: Vec<String>) -> Self {
        let vision_models = models
            .iter()
            .filter(|model| vision_model_name(model))
            .cloned()
            .collect();
        Self {
            available: true,
            models,
            vision_models,
            error_kind: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OllamaEndpoint {
    address: SocketAddr,
    host_header: &'static str,
}

pub fn discover_ollama() -> OllamaDiscovery {
    discover_ollama_from_url("http://127.0.0.1:11434")
}

pub fn discover_ollama_from_url(url: &str) -> OllamaDiscovery {
    let endpoint = match parse_ollama_endpoint(url) {
        Ok(endpoint) => endpoint,
        Err(error_kind) => return OllamaDiscovery::unavailable(error_kind),
    };
    discover_with(&endpoint, &TcpTransport)
}

fn discover_with(endpoint: &OllamaEndpoint, transport: &dyn TagsTransport) -> OllamaDiscovery {
    let raw_response = match transport.get_tags(endpoint) {
        Ok(response) => response,
        Err(error_kind) => return OllamaDiscovery::unavailable(error_kind),
    };
    let body = match decode_http_response(&raw_response) {
        Ok(body) => body,
        Err(error_kind) => return OllamaDiscovery::unavailable(error_kind),
    };
    match parse_ollama_tags(&body) {
        Ok(models) => OllamaDiscovery::available(models),
        Err(error_kind) => OllamaDiscovery::unavailable(error_kind),
    }
}

fn parse_ollama_endpoint(raw: &str) -> Result<OllamaEndpoint, OllamaErrorKind> {
    if raw.is_empty() || raw.len() > 128 || raw.trim() != raw || raw.chars().any(char::is_control) {
        return Err(OllamaErrorKind::InvalidEndpoint);
    }
    let value = raw.strip_suffix('/').unwrap_or(raw);
    let Some((scheme, authority)) = value.split_once("://") else {
        return Err(OllamaErrorKind::InvalidEndpoint);
    };
    if !scheme.eq_ignore_ascii_case("http") {
        return Err(OllamaErrorKind::InvalidEndpoint);
    }
    let host_header = if authority.eq_ignore_ascii_case("127.0.0.1:11434") {
        "127.0.0.1:11434"
    } else if authority.eq_ignore_ascii_case("localhost:11434") {
        "localhost:11434"
    } else {
        return Err(OllamaErrorKind::InvalidEndpoint);
    };
    Ok(OllamaEndpoint {
        address: OLLAMA_ADDRESS,
        host_header,
    })
}

trait TagsTransport {
    fn get_tags(&self, endpoint: &OllamaEndpoint) -> Result<Vec<u8>, OllamaErrorKind>;
}

struct TcpTransport;

impl TagsTransport for TcpTransport {
    fn get_tags(&self, endpoint: &OllamaEndpoint) -> Result<Vec<u8>, OllamaErrorKind> {
        let mut stream = TcpStream::connect_timeout(&endpoint.address, CONNECT_TIMEOUT)
            .map_err(|error| classify_io_error(&error, true))?;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
        write!(
            stream,
            "GET /api/tags HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
            endpoint.host_header
        )
        .map_err(|error| classify_io_error(&error, false))?;

        let limit = MAX_RESPONSE_BYTES.saturating_add(MAX_HEADER_BYTES).saturating_add(1);
        let mut response = Vec::new();
        stream
            .take(limit as u64)
            .read_to_end(&mut response)
            .map_err(|error| classify_io_error(&error, false))?;
        if response.len() >= limit {
            return Err(OllamaErrorKind::ResponseTooLarge);
        }
        Ok(response)
    }
}

fn classify_io_error(error: &std::io::Error, connecting: bool) -> OllamaErrorKind {
    match error.kind() {
        IoErrorKind::TimedOut | IoErrorKind::WouldBlock => OllamaErrorKind::Timeout,
        _ if connecting => OllamaErrorKind::ConnectFailed,
        _ => OllamaErrorKind::IoFailed,
    }
}

fn decode_http_response(response: &[u8]) -> Result<Vec<u8>, OllamaErrorKind> {
    let Some(header_end) = response.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err(if response.len() > MAX_HEADER_BYTES {
            OllamaErrorKind::ResponseTooLarge
        } else {
            OllamaErrorKind::MalformedHttp
        });
    };
    if header_end > MAX_HEADER_BYTES {
        return Err(OllamaErrorKind::ResponseTooLarge);
    }
    let head = std::str::from_utf8(&response[..header_end]).map_err(|_| OllamaErrorKind::MalformedHttp)?;
    let mut lines = head.lines();
    let status_line = lines.next().ok_or(OllamaErrorKind::MalformedHttp)?;
    let mut status_parts = status_line.split_whitespace();
    let protocol = status_parts.next().ok_or(OllamaErrorKind::MalformedHttp)?;
    let status = status_parts
        .next()
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or(OllamaErrorKind::MalformedHttp)?;
    if !protocol.eq_ignore_ascii_case("HTTP/1.0") && !protocol.eq_ignore_ascii_case("HTTP/1.1") {
        return Err(OllamaErrorKind::MalformedHttp);
    }
    if (300..400).contains(&status) {
        return Err(OllamaErrorKind::RedirectNotAllowed);
    }
    if status != 200 {
        return Err(OllamaErrorKind::UnexpectedStatus);
    }

    let mut chunked = false;
    let mut content_length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(OllamaErrorKind::MalformedHttp);
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            if !value.eq_ignore_ascii_case("chunked") {
                return Err(OllamaErrorKind::MalformedHttp);
            }
            chunked = true;
        } else if name.eq_ignore_ascii_case("content-length") {
            let parsed = value.parse::<usize>().map_err(|_| OllamaErrorKind::MalformedHttp)?;
            if content_length.is_some_and(|existing| existing != parsed) {
                return Err(OllamaErrorKind::MalformedHttp);
            }
            content_length = Some(parsed);
        }
    }
    let body = &response[header_end + 4..];
    if chunked {
        return decode_chunked(body);
    }
    if let Some(length) = content_length {
        if length > MAX_RESPONSE_BYTES {
            return Err(OllamaErrorKind::ResponseTooLarge);
        }
        if body.len() < length {
            return Err(OllamaErrorKind::MalformedHttp);
        }
        return Ok(body[..length].to_vec());
    }
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(OllamaErrorKind::ResponseTooLarge);
    }
    Ok(body.to_vec())
}

fn decode_chunked(mut body: &[u8]) -> Result<Vec<u8>, OllamaErrorKind> {
    let mut decoded = Vec::new();
    loop {
        let line_end = body
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or(OllamaErrorKind::MalformedHttp)?;
        let size_text = std::str::from_utf8(&body[..line_end]).map_err(|_| OllamaErrorKind::MalformedHttp)?;
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or_default().trim(), 16)
            .map_err(|_| OllamaErrorKind::MalformedHttp)?;
        body = &body[line_end + 2..];
        if size == 0 {
            return Ok(decoded);
        }
        if decoded.len().saturating_add(size) > MAX_RESPONSE_BYTES {
            return Err(OllamaErrorKind::ResponseTooLarge);
        }
        let framed = size.checked_add(2).ok_or(OllamaErrorKind::MalformedHttp)?;
        if body.len() < framed || &body[size..framed] != b"\r\n" {
            return Err(OllamaErrorKind::MalformedHttp);
        }
        decoded.extend_from_slice(&body[..size]);
        body = &body[framed..];
    }
}

pub fn parse_ollama_tags(body: &[u8]) -> Result<Vec<String>, OllamaErrorKind> {
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(OllamaErrorKind::ResponseTooLarge);
    }
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|_| OllamaErrorKind::InvalidJson)?;
    let entries = value
        .get("models")
        .and_then(serde_json::Value::as_array)
        .ok_or(OllamaErrorKind::InvalidJson)?;
    let mut models = BTreeSet::new();
    for entry in entries {
        let name = match entry.get("name") {
            None | Some(serde_json::Value::Null) => entry.get("model").and_then(serde_json::Value::as_str),
            Some(serde_json::Value::String(name)) => Some(name.as_str()),
            Some(_) => None,
        };
        let Some(name) = name.filter(|name| valid_model_name(name)) else {
            continue;
        };
        models.insert(name.to_string());
        if models.len() == MAX_MODELS {
            break;
        }
    }
    Ok(models.into_iter().collect())
}

fn valid_model_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_MODEL_NAME_BYTES
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'/' | b'@' | b'+'))
}

fn vision_model_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    VISION_HINTS.iter().any(|hint| lower.contains(hint))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatGptPlanProbe {
    #[default]
    NotChecked,
    CliMissing,
    SignedOut,
    Supported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelReadinessStatus {
    Ready,
    Demo,
    MissingModel,
    MissingKey,
    LocalUnavailable,
    LocalModelNotSelected,
    LocalModelMissing,
    LocalSelectedNotVision,
    LocalNoVisionModel,
    ChatGptCheckRequired,
    ChatGptCliMissing,
    ChatGptSignedOut,
    ChatGptSupported,
    UnsupportedProvider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelReadinessAction {
    None,
    UseDemo,
    EnterModel,
    ConfigureKey,
    StartOllama,
    SelectVisionModel,
    PullVisionModel,
    CheckChatGptCli,
    SignInChatGpt,
    ChooseSupportedProvider,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelReadiness {
    pub provider: String,
    pub model: String,
    pub status: ModelReadinessStatus,
    pub ready: bool,
    pub real_work: bool,
    pub offline_only: bool,
    pub requires_dry_run: bool,
    pub action: ModelReadinessAction,
    pub recommended_local_model: Option<String>,
}

impl ModelReadiness {
    fn new(
        provider: &str,
        model: &str,
        status: ModelReadinessStatus,
        ready: bool,
        real_work: bool,
        action: ModelReadinessAction,
        recommended_local_model: Option<String>,
    ) -> Self {
        Self {
            provider: provider.trim().to_ascii_lowercase(),
            model: model.trim().to_string(),
            status,
            ready,
            real_work,
            offline_only: status == ModelReadinessStatus::Demo,
            requires_dry_run: status == ModelReadinessStatus::Demo,
            action,
            recommended_local_model,
        }
    }
}

pub fn assess_model_readiness(
    provider: &str,
    model: &str,
    key_configured: bool,
    ollama: Option<&OllamaDiscovery>,
    chatgpt_probe: ChatGptPlanProbe,
) -> ModelReadiness {
    let normalized = provider.trim().to_ascii_lowercase().replace('-', "_");
    let model = model.trim();
    if matches!(normalized.as_str(), "demo" | "fake" | "fake_demo") {
        return ModelReadiness::new(
            provider,
            model,
            ModelReadinessStatus::Demo,
            true,
            false,
            ModelReadinessAction::UseDemo,
            None,
        );
    }
    if matches!(normalized.as_str(), "local" | "ollama") {
        return local_readiness(provider, model, ollama);
    }
    if normalized == "magpie" {
        return if model.is_empty() {
            ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::MissingModel,
                false,
                false,
                ModelReadinessAction::EnterModel,
                None,
            )
        } else {
            ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::Ready,
                true,
                true,
                ModelReadinessAction::None,
                None,
            )
        };
    }
    if matches!(normalized.as_str(), "chatgpt" | "codex" | "chat_gpt") {
        return match chatgpt_probe {
            ChatGptPlanProbe::NotChecked => ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::ChatGptCheckRequired,
                false,
                false,
                ModelReadinessAction::CheckChatGptCli,
                None,
            ),
            ChatGptPlanProbe::CliMissing => ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::ChatGptCliMissing,
                false,
                false,
                ModelReadinessAction::CheckChatGptCli,
                None,
            ),
            ChatGptPlanProbe::SignedOut => ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::ChatGptSignedOut,
                false,
                false,
                ModelReadinessAction::SignInChatGpt,
                None,
            ),
            ChatGptPlanProbe::Supported => ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::ChatGptSupported,
                true,
                true,
                ModelReadinessAction::None,
                None,
            ),
        };
    }
    if !matches!(
        normalized.as_str(),
        "openrouter" | "openai" | "anthropic" | "gemini" | "deepseek"
    ) {
        return ModelReadiness::new(
            provider,
            model,
            ModelReadinessStatus::UnsupportedProvider,
            false,
            false,
            ModelReadinessAction::ChooseSupportedProvider,
            None,
        );
    }
    if model.is_empty() {
        return ModelReadiness::new(
            provider,
            model,
            ModelReadinessStatus::MissingModel,
            false,
            false,
            ModelReadinessAction::EnterModel,
            None,
        );
    }
    if !key_configured {
        return ModelReadiness::new(
            provider,
            model,
            ModelReadinessStatus::MissingKey,
            false,
            false,
            ModelReadinessAction::ConfigureKey,
            None,
        );
    }
    ModelReadiness::new(
        provider,
        model,
        ModelReadinessStatus::Ready,
        true,
        true,
        ModelReadinessAction::None,
        None,
    )
}

fn local_readiness(provider: &str, model: &str, discovery: Option<&OllamaDiscovery>) -> ModelReadiness {
    let Some(discovery) = discovery.filter(|discovery| discovery.available) else {
        return ModelReadiness::new(
            provider,
            model,
            ModelReadinessStatus::LocalUnavailable,
            false,
            false,
            ModelReadinessAction::StartOllama,
            None,
        );
    };
    let recommended = discovery.vision_models.first().cloned();
    if model.is_empty() {
        return if recommended.is_some() {
            ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::LocalModelNotSelected,
                false,
                false,
                ModelReadinessAction::SelectVisionModel,
                recommended,
            )
        } else {
            ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::LocalNoVisionModel,
                false,
                false,
                ModelReadinessAction::PullVisionModel,
                None,
            )
        };
    }
    if !discovery.models.iter().any(|candidate| candidate == model) {
        return if recommended.is_some() {
            ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::LocalModelMissing,
                false,
                false,
                ModelReadinessAction::SelectVisionModel,
                recommended,
            )
        } else {
            ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::LocalNoVisionModel,
                false,
                false,
                ModelReadinessAction::PullVisionModel,
                None,
            )
        };
    }
    if !discovery.vision_models.iter().any(|candidate| candidate == model) {
        return if recommended.is_some() {
            ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::LocalSelectedNotVision,
                false,
                false,
                ModelReadinessAction::SelectVisionModel,
                recommended,
            )
        } else {
            ModelReadiness::new(
                provider,
                model,
                ModelReadinessStatus::LocalNoVisionModel,
                false,
                false,
                ModelReadinessAction::PullVisionModel,
                None,
            )
        };
    }
    ModelReadiness::new(
        provider,
        model,
        ModelReadinessStatus::Ready,
        true,
        true,
        ModelReadinessAction::None,
        recommended,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeTransport {
        result: Result<Vec<u8>, OllamaErrorKind>,
    }

    impl TagsTransport for FakeTransport {
        fn get_tags(&self, _endpoint: &OllamaEndpoint) -> Result<Vec<u8>, OllamaErrorKind> {
            self.result.clone()
        }
    }

    fn http_response(body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    #[test]
    fn only_the_two_explicit_loopback_ollama_addresses_are_accepted() {
        assert!(parse_ollama_endpoint("http://127.0.0.1:11434").is_ok());
        assert!(parse_ollama_endpoint("HTTP://LOCALHOST:11434/").is_ok());

        for rejected in [
            "https://127.0.0.1:11434",
            "http://127.0.0.2:11434",
            "http://0.0.0.0:11434",
            "http://example.com:11434",
            "http://[::1]:11434",
            "http://user@127.0.0.1:11434",
            "http://127.0.0.1:11434/api/tags",
            "http://127.0.0.1:11434/?x=1",
            "http://127.0.0.1:11435",
        ] {
            assert_eq!(
                parse_ollama_endpoint(rejected),
                Err(OllamaErrorKind::InvalidEndpoint),
                "{rejected}"
            );
        }
    }

    #[test]
    fn model_parser_deduplicates_sorts_skips_unsafe_names_and_caps_output() {
        let body = br#"{
            "models": [
                {"name":"vision:z","model":"ignored"},
                {"name":"llama3.2:latest"},
                {"model":"llava:13b"},
                {"name":"bad name"},
                {"name":"bad\nname"},
                {"name":7,"model":"fallback-is-not-used"},
                {"name":null,"model":"qwen3-vl:4b"},
                {"name":"vision:z"}
            ]
        }"#;
        let models = parse_ollama_tags(body).unwrap();
        assert_eq!(models, ["llama3.2:latest", "llava:13b", "qwen3-vl:4b", "vision:z"]);

        let many = serde_json::json!({
            "models": (0..650)
                .map(|index| serde_json::json!({"name": format!("model-{index:04}")}))
                .collect::<Vec<_>>()
        });
        let parsed = parse_ollama_tags(&serde_json::to_vec(&many).unwrap()).unwrap();
        assert_eq!(parsed.len(), MAX_MODELS);
    }

    #[test]
    fn malformed_or_wrong_shape_json_is_structured_and_contains_no_response_data() {
        let sentinel = b"<html>SENTINEL-private-response</html>";
        assert_eq!(parse_ollama_tags(sentinel), Err(OllamaErrorKind::InvalidJson));
        assert_eq!(
            parse_ollama_tags(br#"{"models":"not-an-array"}"#),
            Err(OllamaErrorKind::InvalidJson)
        );
    }

    #[test]
    fn http_decoder_rejects_redirects_truncation_wrong_status_and_oversize_bodies() {
        let redirect = b"HTTP/1.1 302 Found\r\nLocation: http://example.com\r\n\r\n";
        assert_eq!(decode_http_response(redirect), Err(OllamaErrorKind::RedirectNotAllowed));
        let wrong = b"HTTP/1.1 500 Internal Server Error\r\n\r\n";
        assert_eq!(decode_http_response(wrong), Err(OllamaErrorKind::UnexpectedStatus));
        let truncated = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n{}";
        assert_eq!(decode_http_response(truncated), Err(OllamaErrorKind::MalformedHttp));
        let oversized = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", MAX_RESPONSE_BYTES + 1);
        assert_eq!(
            decode_http_response(oversized.as_bytes()),
            Err(OllamaErrorKind::ResponseTooLarge)
        );
    }

    #[test]
    fn chunked_body_is_bounded_and_decoded_without_following_anything() {
        let response = concat!(
            "HTTP/1.1 200 OK\r\n",
            "Transfer-Encoding: chunked\r\n\r\n",
            "9\r\n{\"models\"\r\n",
            "4\r\n:[]}\r\n",
            "0\r\n\r\n"
        );
        assert_eq!(decode_http_response(response.as_bytes()).unwrap(), br#"{"models":[]}"#);
        let malformed = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nx\r\n";
        assert_eq!(decode_http_response(malformed), Err(OllamaErrorKind::MalformedHttp));
    }

    #[test]
    fn injected_transport_supplies_only_fixed_endpoint_data() {
        let endpoint = parse_ollama_endpoint("http://localhost:11434/").unwrap();
        let body = r#"{"models":[{"name":"qwen3-vl:4b"},{"name":"plain:7b"}]}"#;
        let transport = FakeTransport {
            result: Ok(http_response(body)),
        };
        let discovery = discover_with(&endpoint, &transport);
        assert!(discovery.available);
        assert_eq!(discovery.models, ["plain:7b", "qwen3-vl:4b"]);
        assert_eq!(discovery.vision_models, ["qwen3-vl:4b"]);
        assert_eq!(discovery.error_kind, None);

        let failed = discover_with(
            &endpoint,
            &FakeTransport {
                result: Err(OllamaErrorKind::Timeout),
            },
        );
        assert!(!failed.available);
        assert_eq!(failed.error_kind, Some(OllamaErrorKind::Timeout));
    }

    #[test]
    fn io_timeouts_are_distinct_from_connection_failures() {
        let timeout = std::io::Error::new(std::io::ErrorKind::TimedOut, "sentinel");
        let refused = std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "sentinel");
        assert_eq!(classify_io_error(&timeout, true), OllamaErrorKind::Timeout);
        assert_eq!(classify_io_error(&refused, true), OllamaErrorKind::ConnectFailed);
    }

    #[test]
    fn cloud_readiness_requires_a_model_and_key_but_never_accepts_a_key_value() {
        let missing = assess_model_readiness("openai", "gpt-test", false, None, ChatGptPlanProbe::NotChecked);
        assert_eq!(missing.status, ModelReadinessStatus::MissingKey);
        assert!(!missing.ready);
        assert_eq!(missing.action, ModelReadinessAction::ConfigureKey);

        let ready = assess_model_readiness("openai", "gpt-test", true, None, ChatGptPlanProbe::NotChecked);
        assert_eq!(ready.status, ModelReadinessStatus::Ready);
        assert!(ready.ready);
        assert!(ready.real_work);

        let no_model = assess_model_readiness("openai", "", true, None, ChatGptPlanProbe::NotChecked);
        assert_eq!(no_model.status, ModelReadinessStatus::MissingModel);
    }

    #[test]
    fn magpie_readiness_requires_a_model_but_no_cloud_key() {
        let ready = assess_model_readiness(
            "magpie",
            "workbuddy/deepseek-v4.1-flash",
            false,
            None,
            ChatGptPlanProbe::NotChecked,
        );
        assert_eq!(ready.status, ModelReadinessStatus::Ready);
        assert!(ready.ready);
        assert!(ready.real_work);
        assert_eq!(ready.action, ModelReadinessAction::None);

        let missing = assess_model_readiness("magpie", "", true, None, ChatGptPlanProbe::NotChecked);
        assert_eq!(missing.status, ModelReadinessStatus::MissingModel);
        assert!(!missing.ready);
    }

    #[test]
    fn demo_is_ready_only_as_an_offline_dry_run() {
        let demo = assess_model_readiness("demo", "demo", false, None, ChatGptPlanProbe::NotChecked);
        assert_eq!(demo.status, ModelReadinessStatus::Demo);
        assert!(demo.ready);
        assert!(!demo.real_work);
        assert!(demo.offline_only);
        assert!(demo.requires_dry_run);
    }

    #[test]
    fn local_readiness_only_recommends_explicit_vision_models() {
        let unavailable = assess_model_readiness("local", "", false, None, ChatGptPlanProbe::NotChecked);
        assert_eq!(unavailable.status, ModelReadinessStatus::LocalUnavailable);
        assert_eq!(unavailable.action, ModelReadinessAction::StartOllama);

        let discovery =
            OllamaDiscovery::available(vec!["llama3.2:latest".into(), "qwen3-vl:4b".into(), "vision:z".into()]);
        let no_vision = assess_model_readiness(
            "local",
            "",
            false,
            Some(&OllamaDiscovery::available(vec!["llama3.2:latest".into()])),
            ChatGptPlanProbe::NotChecked,
        );
        assert_eq!(no_vision.status, ModelReadinessStatus::LocalNoVisionModel);
        assert_eq!(no_vision.recommended_local_model, None);

        let not_selected = assess_model_readiness("local", "", false, Some(&discovery), ChatGptPlanProbe::NotChecked);
        assert_eq!(not_selected.status, ModelReadinessStatus::LocalModelNotSelected);
        assert_eq!(not_selected.recommended_local_model.as_deref(), Some("qwen3-vl:4b"));

        let not_vision = assess_model_readiness(
            "local",
            "llama3.2:latest",
            false,
            Some(&discovery),
            ChatGptPlanProbe::NotChecked,
        );
        assert_eq!(not_vision.status, ModelReadinessStatus::LocalSelectedNotVision);
        assert_eq!(not_vision.recommended_local_model.as_deref(), Some("qwen3-vl:4b"));

        let missing = assess_model_readiness(
            "local",
            "absent:7b",
            false,
            Some(&discovery),
            ChatGptPlanProbe::NotChecked,
        );
        assert_eq!(missing.status, ModelReadinessStatus::LocalModelMissing);

        let ready = assess_model_readiness(
            "local",
            "qwen3-vl:4b",
            false,
            Some(&discovery),
            ChatGptPlanProbe::NotChecked,
        );
        assert_eq!(ready.status, ModelReadinessStatus::Ready);
        assert!(ready.ready);
    }

    #[test]
    fn chatgpt_plan_is_not_claimed_ready_until_an_external_probe_supports_it() {
        let unchecked = assess_model_readiness("chatgpt", "default", false, None, ChatGptPlanProbe::NotChecked);
        assert_eq!(unchecked.status, ModelReadinessStatus::ChatGptCheckRequired);
        assert!(!unchecked.ready);

        let missing = assess_model_readiness("chatgpt", "default", false, None, ChatGptPlanProbe::CliMissing);
        assert_eq!(missing.status, ModelReadinessStatus::ChatGptCliMissing);

        let signed_out = assess_model_readiness("chatgpt", "default", false, None, ChatGptPlanProbe::SignedOut);
        assert_eq!(signed_out.status, ModelReadinessStatus::ChatGptSignedOut);

        let supported = assess_model_readiness("chatgpt", "default", false, None, ChatGptPlanProbe::Supported);
        assert_eq!(supported.status, ModelReadinessStatus::ChatGptSupported);
        assert!(supported.real_work);
    }
}
