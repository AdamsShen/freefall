use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

const DEFAULT_GATEWAY: &str = "http://127.0.0.1:3425/v1";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_MODELS: usize = 500;

#[derive(Debug, Clone)]
struct LoopbackHttp {
    addr: SocketAddr,
    host: String,
    base_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MagpieModels {
    pub gateway: String,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MagpieConfiguration {
    pub gateway: String,
    pub model: String,
    pub provider: String,
    pub restart_required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSelection {
    pub gateway: String,
    pub model: String,
}

pub fn inspect(gateway: &str) -> Result<MagpieModels, String> {
    let gateway = normalize_gateway(gateway)?;
    let http = parse_loopback_http(&gateway)?;
    let body = get(&http, "models")?;
    let response: serde_json::Value =
        serde_json::from_slice(&body).map_err(|error| format!("Magpie returned invalid JSON: {error}"))?;
    let mut models = response
        .get("data")
        .and_then(serde_json::Value::as_array)
        .ok_or("Magpie /models response has no data list")?
        .iter()
        .filter_map(|item| item.get("id").and_then(serde_json::Value::as_str))
        .filter(|id| valid_model(id))
        .map(str::to_owned)
        .take(MAX_MODELS)
        .collect::<Vec<_>>();
    models.sort();
    models.dedup();
    if models.is_empty() {
        return Err("Magpie reported no usable models".into());
    }
    Ok(MagpieModels { gateway, models })
}

pub fn configure(gateway: &str, model: &str) -> Result<MagpieConfiguration, String> {
    let gateway = normalize_gateway(gateway)?;
    let model = model.trim();
    if !valid_model(model) {
        return Err("choose a non-empty model without control characters".into());
    }
    let provider = format!("openai-compatible:{model}");
    let path = config_path();
    update_brain_config(&path, &provider, &gateway)?;
    Ok(MagpieConfiguration {
        gateway,
        model: model.into(),
        provider,
        restart_required: true,
    })
}

pub fn saved_selection() -> Option<SavedSelection> {
    let text = fs::read_to_string(config_path()).ok()?;
    parse_saved_selection(&text)
}

fn valid_model(model: &str) -> bool {
    !model.is_empty() && model.len() <= 256 && !model.chars().any(char::is_control)
}

fn normalize_gateway(raw: &str) -> Result<String, String> {
    let mut value = raw.trim().trim_end_matches('/').to_string();
    if value.is_empty() {
        value = DEFAULT_GATEWAY.into();
    }
    if value
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("Magpie gateway cannot contain whitespace or control characters".into());
    }
    parse_loopback_http(&value)?;
    Ok(value)
}

fn parse_loopback_http(raw: &str) -> Result<LoopbackHttp, String> {
    let authority_and_path = raw
        .strip_prefix("http://")
        .ok_or("Magpie gateway must use http:// on this computer")?;
    if authority_and_path.contains('@') || authority_and_path.contains('?') || authority_and_path.contains('#') {
        return Err("Magpie gateway cannot contain credentials, a query, or a fragment".into());
    }
    let (authority, path) = match authority_and_path.split_once('/') {
        Some((authority, path)) => (authority, format!("/{path}")),
        None => (authority_and_path, String::new()),
    };
    if authority.is_empty() {
        return Err("Magpie gateway is missing its host".into());
    }
    let host = if authority.starts_with('[') {
        authority
            .split_once(']')
            .map(|(host, _)| format!("{host}]"))
            .ok_or("invalid IPv6 Magpie gateway")?
    } else {
        authority.split(':').next().unwrap_or_default().to_string()
    };
    if host != "127.0.0.1" && host != "localhost" && host != "[::1]" {
        return Err("Magpie gateway must use a local loopback address".into());
    }
    let addr = authority
        .parse::<SocketAddr>()
        .or_else(|_| {
            let port = authority
                .rsplit_once(':')
                .map(|(_, port)| port)
                .ok_or_else(|| "missing port".to_string())?
                .parse::<u16>()
                .map_err(|_| "invalid port".to_string())?;
            if host == "localhost" {
                format!("127.0.0.1:{port}").parse::<SocketAddr>()
            } else if host.starts_with('[') {
                format!("{host}:{port}").parse::<SocketAddr>()
            } else {
                format!("{host}:{port}").parse::<SocketAddr>()
            }
            .map_err(|error| error.to_string())
        })
        .map_err(|error| format!("invalid Magpie gateway address: {error}"))?;
    if !addr.ip().is_loopback() {
        return Err("Magpie gateway must use a local loopback address".into());
    }
    Ok(LoopbackHttp {
        addr,
        host: authority.into(),
        base_path: path.trim_end_matches('/').to_string(),
    })
}

fn get(http: &LoopbackHttp, endpoint: &str) -> Result<Vec<u8>, String> {
    let mut stream = TcpStream::connect_timeout(&http.addr, Duration::from_secs(2))
        .map_err(|error| format!("cannot reach Magpie at {}: {error}", http.addr))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let path = format!("{}/{endpoint}", http.base_path);
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
        http.host
    )
    .map_err(|error| format!("cannot send request to Magpie: {error}"))?;
    let mut response = Vec::new();
    stream
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut response)
        .map_err(|error| format!("cannot read Magpie response: {error}"))?;
    if response.len() > MAX_RESPONSE_BYTES {
        return Err("Magpie response is too large".into());
    }
    decode_http_response(&response)
}

fn decode_http_response(response: &[u8]) -> Result<Vec<u8>, String> {
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or("Magpie returned an incomplete HTTP response")?;
    let head = std::str::from_utf8(&response[..split]).map_err(|_| "Magpie returned invalid HTTP headers")?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or("Magpie returned no HTTP status")?;
    if status != 200 {
        return Err(format!("Magpie returned HTTP {status}"));
    }
    let body = &response[split + 4..];
    if head
        .lines()
        .any(|line| line.eq_ignore_ascii_case("Transfer-Encoding: chunked"))
    {
        decode_chunked(body)
    } else {
        Ok(body.to_vec())
    }
}

fn decode_chunked(mut body: &[u8]) -> Result<Vec<u8>, String> {
    let mut decoded = Vec::new();
    loop {
        let line_end = body
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or("Magpie returned an incomplete chunked response")?;
        let size_text = std::str::from_utf8(&body[..line_end]).map_err(|_| "Magpie returned an invalid chunk size")?;
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or_default().trim(), 16)
            .map_err(|_| "Magpie returned an invalid chunk size")?;
        body = &body[line_end + 2..];
        if size == 0 {
            break;
        }
        if body.len() < size + 2 || &body[size..size + 2] != b"\r\n" {
            return Err("Magpie returned an incomplete chunk".into());
        }
        if decoded.len() + size > MAX_RESPONSE_BYTES {
            return Err("Magpie response is too large".into());
        }
        decoded.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
    Ok(decoded)
}

fn config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("FREEFALL_BRAIN_CONFIG").filter(|value| !value.is_empty()) {
        return PathBuf::from(path);
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".config").join("freefall").join("config.toml")
}

fn update_brain_config(path: &Path, provider: &str, gateway: &str) -> Result<(), String> {
    let current = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("cannot read brain config: {error}")),
    };
    let updated = update_toml(&current, provider, gateway)?;
    let parent = path.parent().ok_or("brain config has no parent directory")?;
    fs::create_dir_all(parent).map_err(|error| format!("cannot create brain config directory: {error}"))?;
    let temporary = path.with_extension(format!("toml.tmp-{}", std::process::id()));
    fs::write(&temporary, updated).map_err(|error| format!("cannot write brain config: {error}"))?;
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("cannot replace brain config: {error}"));
    }
    Ok(())
}

fn parse_saved_selection(input: &str) -> Option<SavedSelection> {
    let mut section = "";
    let mut provider = None;
    let mut gateway = None;
    for raw in input.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if section.is_empty() && key == "provider" {
            provider = quoted_toml_value(value.trim());
        } else if section == "base_urls" && key == "openai-compatible" {
            gateway = quoted_toml_value(value.trim());
        }
    }
    let model = provider?.strip_prefix("openai-compatible:")?.to_string();
    if !valid_model(&model) {
        return None;
    }
    let gateway = normalize_gateway(&gateway?).ok()?;
    Some(SavedSelection { gateway, model })
}

fn quoted_toml_value(raw: &str) -> Option<String> {
    if raw.starts_with('"') && raw.ends_with('"') {
        serde_json::from_str(raw).ok()
    } else {
        None
    }
}

fn update_toml(input: &str, provider: &str, gateway: &str) -> Result<String, String> {
    let newline = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = input.ends_with('\n');
    let mut lines = input.lines().map(str::to_owned).collect::<Vec<_>>();
    let first_section = lines
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .unwrap_or(lines.len());
    let provider_line = format!("provider = \"{}\"", escape_toml(provider));
    if let Some(index) = lines[..first_section]
        .iter()
        .position(|line| line.split('=').next().is_some_and(|key| key.trim() == "provider"))
    {
        lines[index] = provider_line;
    } else {
        lines.insert(first_section, provider_line);
    }

    let base_header = lines.iter().position(|line| line.trim() == "[base_urls]").or_else(|| {
        let section = lines
            .iter()
            .position(|line| line.trim_start().starts_with('[') && line.trim() != "[base_urls]");
        section
    });
    let base_line = format!("openai-compatible = \"{}\"", escape_toml(gateway));
    if let Some(header) = lines.iter().position(|line| line.trim() == "[base_urls]") {
        let next_section = lines[header + 1..]
            .iter()
            .position(|line| line.trim_start().starts_with('['))
            .map(|offset| header + 1 + offset)
            .unwrap_or(lines.len());
        if let Some(offset) = lines[header + 1..next_section].iter().position(|line| {
            line.split('=')
                .next()
                .is_some_and(|key| key.trim() == "openai-compatible")
        }) {
            lines[header + 1 + offset] = base_line;
        } else {
            lines.insert(next_section, base_line);
        }
    } else {
        let insertion = base_header.unwrap_or(lines.len());
        if insertion > 0 && !lines[insertion - 1].trim().is_empty() {
            lines.insert(insertion, String::new());
        }
        let insert_at = lines
            .iter()
            .position(|line| line.trim() == "[base_urls]")
            .unwrap_or(insertion + usize::from(insertion > 0));
        lines.insert(insert_at, "[base_urls]".into());
        lines.insert(insert_at + 1, base_line);
    }
    let mut output = lines.join(newline);
    if trailing || !input.is_empty() || !lines.is_empty() {
        output.push_str(newline);
    }
    Ok(output)
}

fn escape_toml(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    fn fake_gateway(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                request.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            assert!(request.starts_with("GET /v1/models HTTP/1.1"));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        format!("http://{address}/v1")
    }

    #[test]
    fn reads_and_sorts_models_from_a_loopback_gateway() {
        let gateway =
            fake_gateway(r#"{"data":[{"id":"workbuddy/model-b"},{"id":"codex/model-a"},{"id":"codex/model-a"}]}"#);
        let models = inspect(&gateway).unwrap();
        assert_eq!(models.models, ["codex/model-a", "workbuddy/model-b"]);
    }

    #[test]
    fn decodes_a_chunked_models_response() {
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n";
        assert_eq!(decode_http_response(response).unwrap(), b"{}");
    }

    #[test]
    fn only_loopback_plain_http_gateways_are_accepted() {
        assert_eq!(
            normalize_gateway("http://127.0.0.1:3425/v1/").unwrap(),
            "http://127.0.0.1:3425/v1"
        );
        assert_eq!(
            normalize_gateway("http://localhost:3425/v1").unwrap(),
            "http://localhost:3425/v1"
        );
        assert!(normalize_gateway("https://127.0.0.1:3425/v1").is_err());
        assert!(normalize_gateway("http://example.com:3425/v1").is_err());
        assert!(normalize_gateway("http://user@127.0.0.1:3425/v1").is_err());
    }

    #[test]
    fn updates_existing_brain_config_without_removing_other_settings() {
        let input = "provider = \"deepseek:deepseek-flash\"\r\ndecider = \"local\"\r\n\r\n[base_urls]\r\ndeepseek = \"https://api.deepseek.com\"\r\n";
        let updated = update_toml(
            input,
            "openai-compatible:workbuddy/deepseek-v4.1-flash",
            "http://127.0.0.1:3425/v1",
        )
        .unwrap();
        assert!(updated.contains("provider = \"openai-compatible:workbuddy/deepseek-v4.1-flash\""));
        assert!(updated.contains("decider = \"local\""));
        assert!(updated.contains("deepseek = \"https://api.deepseek.com\""));
        assert!(updated.contains("openai-compatible = \"http://127.0.0.1:3425/v1\""));
    }

    #[test]
    fn creates_a_config_with_provider_and_base_url_sections() {
        let updated = update_toml("", "openai-compatible:codex/model", "http://127.0.0.1:3425/v1").unwrap();
        assert_eq!(
            updated,
            "provider = \"openai-compatible:codex/model\"\n\n[base_urls]\nopenai-compatible = \"http://127.0.0.1:3425/v1\"\n"
        );
        assert_eq!(
            parse_saved_selection(&updated),
            Some(SavedSelection {
                gateway: "http://127.0.0.1:3425/v1".into(),
                model: "codex/model".into(),
            })
        );
    }

    #[test]
    fn selection_migration_only_accepts_a_loopback_openai_compatible_gateway() {
        let local = "provider = \"openai-compatible:workbuddy/deepseek-v4.1-flash\"\n[base_urls]\nopenai-compatible = \"http://localhost:3425/v1/\"\n";
        assert_eq!(
            parse_saved_selection(local),
            Some(SavedSelection {
                gateway: "http://localhost:3425/v1".into(),
                model: "workbuddy/deepseek-v4.1-flash".into(),
            })
        );
        let remote = "provider = \"openai-compatible:workbuddy/model\"\n[base_urls]\nopenai-compatible = \"https://example.com/v1\"\n";
        assert_eq!(parse_saved_selection(remote), None);
        let cloud =
            "provider = \"deepseek:deepseek-flash\"\n[base_urls]\nopenai-compatible = \"http://127.0.0.1:3425/v1\"\n";
        assert_eq!(parse_saved_selection(cloud), None);
    }

    #[test]
    fn replaces_the_config_file_on_windows_without_leaving_a_temporary_file() {
        let root = std::env::temp_dir().join(format!(
            "freefall-magpie-config-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = root.join("config.toml");
        update_brain_config(&path, "openai-compatible:codex/model-a", "http://127.0.0.1:3425/v1").unwrap();
        update_brain_config(&path, "openai-compatible:codex/model-b", "http://127.0.0.1:3425/v1").unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("openai-compatible:codex/model-b"));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }
}
