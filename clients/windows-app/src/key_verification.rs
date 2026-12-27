use serde::Serialize;

use crate::model_credentials;
use crate::model_settings::ModelProvider;

const CONNECT_TIMEOUT_MS: u32 = 10_000;
const IO_TIMEOUT_MS: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyCheckVerdict {
    Valid,
    Limited,
    Refused,
    Unreachable,
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCheckRoute {
    pub endpoint: &'static str,
    pub header_kind: KeyHeader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyHeader {
    Bearer,
    Anthropic,
    Gemini,
}

pub fn route(provider: ModelProvider) -> Option<KeyCheckRoute> {
    let (endpoint, header_kind) = match provider {
        ModelProvider::OpenRouter => ("https://openrouter.ai/api/v1/key", KeyHeader::Bearer),
        ModelProvider::OpenAi => ("https://api.openai.com/v1/models", KeyHeader::Bearer),
        ModelProvider::Anthropic => ("https://api.anthropic.com/v1/models", KeyHeader::Anthropic),
        ModelProvider::Gemini => (
            "https://generativelanguage.googleapis.com/v1beta/models",
            KeyHeader::Gemini,
        ),
        ModelProvider::DeepSeek => ("https://api.deepseek.com/models", KeyHeader::Bearer),
        ModelProvider::ChatGpt | ModelProvider::Local | ModelProvider::Magpie | ModelProvider::Demo => return None,
    };
    Some(KeyCheckRoute { endpoint, header_kind })
}

pub fn verdict(status: Option<u16>) -> KeyCheckVerdict {
    match status {
        Some(200..=299) => KeyCheckVerdict::Valid,
        Some(401 | 403 | 400) => KeyCheckVerdict::Refused,
        Some(402 | 429) => KeyCheckVerdict::Limited,
        _ => KeyCheckVerdict::Unreachable,
    }
}

pub fn verify(provider: ModelProvider, api_key: &str) -> Result<KeyCheckVerdict, String> {
    let Some(route) = route(provider) else {
        return Ok(KeyCheckVerdict::NotApplicable);
    };
    let api_key = model_credentials::validate_api_key(provider, api_key)?;
    #[cfg(windows)]
    {
        Ok(verdict(request_status(route, &api_key)))
    }
    #[cfg(not(windows))]
    {
        let _ = (route, api_key);
        Ok(KeyCheckVerdict::Unreachable)
    }
}

#[cfg(windows)]
fn request_status(route: KeyCheckRoute, api_key: &str) -> Option<u16> {
    let (secure, host, port, path) = parse_https_endpoint(route.endpoint).ok()?;
    if !secure || api_key.contains(['\r', '\n']) {
        return None;
    }
    let headers = match route.header_kind {
        KeyHeader::Bearer => format!("Authorization: Bearer {api_key}\r\n"),
        KeyHeader::Anthropic => {
            format!("x-api-key: {api_key}\r\nanthropic-version: 2023-06-01\r\n")
        }
        KeyHeader::Gemini => format!("x-goog-api-key: {api_key}\r\n"),
    };
    request_status_winhttp(secure, &host, port, &path, &headers).ok()
}

#[cfg(windows)]
struct WinHttpHandle(*mut std::ffi::c_void);

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = windows::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn parse_https_endpoint(endpoint: &str) -> Result<(bool, String, u16, String), String> {
    let (secure, rest) = if let Some(rest) = endpoint.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = endpoint.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err("key verification endpoint must use http or https".into());
    };
    let (authority, path) = rest
        .split_once('/')
        .map(|(authority, path)| (authority, format!("/{path}")))
        .unwrap_or((rest, "/".into()));
    if authority.is_empty() || authority.contains('@') {
        return Err("key verification endpoint authority is invalid".into());
    }
    let (host, port) = if let Some((host, port)) = authority.rsplit_once(':') {
        let port = port
            .parse::<u16>()
            .map_err(|_| "key verification endpoint port is invalid".to_string())?;
        (host.to_string(), port)
    } else {
        (authority.to_string(), if secure { 443 } else { 80 })
    };
    if host.is_empty() {
        return Err("key verification endpoint host is invalid".into());
    }
    Ok((secure, host, port, path))
}

#[cfg(windows)]
fn request_status_winhttp(secure: bool, host: &str, port: u16, path: &str, headers: &str) -> Result<u16, String> {
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_OPTION_CONNECT_TIMEOUT, WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, WINHTTP_OPTION_RECEIVE_TIMEOUT,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryHeaders, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    };
    use windows::core::{PCWSTR, w};

    let session = WinHttpHandle(unsafe {
        WinHttpOpen(
            w!("Freefall/0.1"),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err("key verification network session failed".into());
    }
    for (option, timeout) in [
        (WINHTTP_OPTION_CONNECT_TIMEOUT, CONNECT_TIMEOUT_MS),
        (WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, IO_TIMEOUT_MS),
        (WINHTTP_OPTION_RECEIVE_TIMEOUT, IO_TIMEOUT_MS),
    ] {
        unsafe { WinHttpSetOption(Some(session.0.cast_const()), option, Some(&timeout.to_ne_bytes())) }
            .map_err(|_| "key verification network timeout setup failed".to_string())?;
    }
    let host = windows::core::HSTRING::from(host);
    let connect = WinHttpHandle(unsafe { WinHttpConnect(session.0, &host, port, 0) });
    if connect.0.is_null() {
        return Err("key verification network connection failed".into());
    }
    let path = windows::core::HSTRING::from(path);
    let request = WinHttpHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            if secure {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            },
        )
    });
    if request.0.is_null() {
        return Err("key verification network request could not be created".into());
    }
    let headers = headers.encode_utf16().collect::<Vec<_>>();
    unsafe {
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)
            .map_err(|_| "key verification request failed".to_string())?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|_| "key verification response failed".to_string())?;
    }
    let mut status = 0u32;
    let mut status_size = std::mem::size_of_val(&status) as u32;
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_size,
            std::ptr::null_mut(),
        )
        .map_err(|_| "key verification status failed".to_string())?;
    }
    Ok(status as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cloud_provider_uses_its_official_models_or_key_endpoint() {
        let expected = [
            (ModelProvider::OpenRouter, "https://openrouter.ai/api/v1/key"),
            (ModelProvider::OpenAi, "https://api.openai.com/v1/models"),
            (ModelProvider::Anthropic, "https://api.anthropic.com/v1/models"),
            (
                ModelProvider::Gemini,
                "https://generativelanguage.googleapis.com/v1beta/models",
            ),
            (ModelProvider::DeepSeek, "https://api.deepseek.com/models"),
        ];
        for (provider, endpoint) in expected {
            assert_eq!(route(provider).unwrap().endpoint, endpoint);
        }
        assert!(route(ModelProvider::Local).is_none());
        assert!(route(ModelProvider::Demo).is_none());
    }

    #[test]
    fn checks_use_the_same_auth_header_shape_as_the_brain() {
        assert_eq!(route(ModelProvider::OpenRouter).unwrap().header_kind, KeyHeader::Bearer);
        assert_eq!(
            route(ModelProvider::Anthropic).unwrap().header_kind,
            KeyHeader::Anthropic
        );
        assert_eq!(route(ModelProvider::Gemini).unwrap().header_kind, KeyHeader::Gemini);
    }

    #[test]
    fn status_classification_separates_refused_limited_and_unreachable() {
        assert_eq!(verdict(Some(204)), KeyCheckVerdict::Valid);
        assert_eq!(verdict(Some(401)), KeyCheckVerdict::Refused);
        assert_eq!(verdict(Some(403)), KeyCheckVerdict::Refused);
        assert_eq!(verdict(Some(400)), KeyCheckVerdict::Refused);
        assert_eq!(verdict(Some(402)), KeyCheckVerdict::Limited);
        assert_eq!(verdict(Some(429)), KeyCheckVerdict::Limited);
        assert_eq!(verdict(Some(500)), KeyCheckVerdict::Unreachable);
        assert_eq!(verdict(None), KeyCheckVerdict::Unreachable);
    }

    #[test]
    fn local_and_demo_do_not_attempt_a_network_check() {
        assert_eq!(
            verify(ModelProvider::Local, "").unwrap(),
            KeyCheckVerdict::NotApplicable
        );
        assert_eq!(verify(ModelProvider::Demo, "").unwrap(), KeyCheckVerdict::NotApplicable);
    }

    #[test]
    fn invalid_pasted_values_are_rejected_before_any_request() {
        for key in ["", "line\r\nbreak", "has space"] {
            assert!(verify(ModelProvider::OpenAi, key).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn verification_endpoints_are_https_without_embedded_credentials() {
        for provider in [
            ModelProvider::OpenRouter,
            ModelProvider::OpenAi,
            ModelProvider::Anthropic,
            ModelProvider::Gemini,
            ModelProvider::DeepSeek,
        ] {
            let route = route(provider).unwrap();
            let (secure, host, port, path) = parse_https_endpoint(route.endpoint).unwrap();
            assert!(secure);
            assert!(!host.is_empty());
            assert_eq!(port, 443);
            assert!(path.starts_with('/'));
            assert!(!route.endpoint.contains('@'));
        }
    }

    #[cfg(all(windows, test))]
    #[test]
    fn winhttp_sends_headers_and_reads_a_real_status_without_a_body() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_for_server = Arc::clone(&captured);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 512];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            *captured_for_server.lock().unwrap() = String::from_utf8_lossy(&request).into();
            stream
                .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
        });

        let status = request_status_winhttp(
            false,
            "127.0.0.1",
            port,
            "/v1/key",
            "Authorization: Bearer disposable-probe\r\n",
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(status, 401);
        let request = captured.lock().unwrap().clone();
        assert!(request.starts_with("GET /v1/key HTTP/1.1"));
        assert!(request.contains("Authorization: Bearer disposable-probe"));
    }
}
