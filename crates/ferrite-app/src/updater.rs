//! Lightweight HTTP update checker/downloader and SHA-256 verification for
//! the Ferrite installer. Uses only `std` (plain HTTP, matching the
//! deployment's `http://dw.ourbore.com:8881/ferrite` download endpoint).

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

/// Default JSON endpoint exposed through the API hub.
pub(crate) const DEFAULT_UPDATE_ENDPOINT: &str =
    "http://apihub.ourbore.com//open/dsapi/invoke/ferriteversion";

const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const MAX_UPDATE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct UpdateManifest {
    pub(crate) version: String,
    pub(crate) build_time: String,
    pub(crate) notes: String,
    pub(crate) installer_url: String,
    pub(crate) installer_size: u64,
    pub(crate) installer_sha256: String,
    pub(crate) portable_url: Option<String>,
    #[allow(dead_code)]
    pub(crate) portable_size: Option<u64>,
    #[allow(dead_code)]
    pub(crate) portable_sha256: Option<String>,
}

#[derive(Debug)]
pub(crate) struct DownloadedUpdate {
    pub(crate) manifest: UpdateManifest,
    pub(crate) path: PathBuf,
}

#[derive(Debug)]
pub(crate) enum UpdateEvent {
    Checked(Result<UpdateManifest, String>),
    Progress { downloaded: u64, total: u64 },
    Downloaded(Result<Box<DownloadedUpdate>, String>),
}

#[derive(Debug)]
pub(crate) enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available(UpdateManifest),
    Downloading {
        downloaded: u64,
        total: u64,
    },
    Ready {
        manifest: UpdateManifest,
        path: PathBuf,
    },
    Error(String),
}

pub(crate) struct UpdateState {
    pub(crate) open: bool,
    pub(crate) phase: UpdatePhase,
    pub(crate) notice: Option<String>,
    pub(crate) receiver: Option<Receiver<UpdateEvent>>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            open: false,
            phase: UpdatePhase::Idle,
            notice: None,
            receiver: None,
        }
    }
}

/// Returns the endpoint, allowing an environment override for testing.
pub(crate) fn update_endpoint() -> String {
    std::env::var("FERRITE_UPDATE_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_UPDATE_ENDPOINT.to_owned())
}

/// Starts a background version check.
pub(crate) fn start_check(endpoint: String, current_version: String) -> Receiver<UpdateEvent> {
    let (sender, receiver) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("ferrite-update-check".to_owned())
        .spawn(move || {
            let result = check_for_update(&endpoint, &current_version);
            let _ = sender.send(UpdateEvent::Checked(result));
        });
    receiver
}

/// Starts downloading and verifying the installer in the background.
pub(crate) fn start_download(manifest: UpdateManifest) -> Receiver<UpdateEvent> {
    let (sender, receiver) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("ferrite-update-download".to_owned())
        .spawn(move || {
            let result = download_update(&manifest, |downloaded, total| {
                let _ = sender.send(UpdateEvent::Progress { downloaded, total });
            })
            .map(|path| {
                Box::new(DownloadedUpdate {
                    manifest: manifest.clone(),
                    path,
                })
            });
            let _ = sender.send(UpdateEvent::Downloaded(result));
        });
    receiver
}

/// Compares dotted numeric versions. Missing segments count as zero.
pub(crate) fn is_newer_version(remote: &str, current: &str) -> bool {
    let parse = |text: &str| -> Vec<u64> {
        text.trim()
            .trim_start_matches('v')
            .split('.')
            .map(|part| {
                let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u64>().unwrap_or(0)
            })
            .collect()
    };
    let mut left = parse(remote);
    let mut right = parse(current);
    let len = left.len().max(right.len());
    left.resize(len, 0);
    right.resize(len, 0);
    left > right
}

/// Fetches the version endpoint and parses the update manifest.
pub(crate) fn check_for_update(
    endpoint: &str,
    _current_version: &str,
) -> Result<UpdateManifest, String> {
    let bytes = http_get_bytes(endpoint, MAX_MANIFEST_BYTES, None)?;
    let text = String::from_utf8(bytes).map_err(|_| "版本服务返回的不是 UTF-8 文本".to_owned())?;
    parse_manifest(&text, "http://dw.ourbore.com:8881/ferrite")
}

fn find_payload(value: &serde_json::Value) -> Option<&serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => {
            if map.contains_key("version")
                && (map.contains_key("installerUrl")
                    || map.contains_key("url")
                    || map.contains_key("dwUrl")
                    || map.contains_key("file"))
            {
                return Some(value);
            }
            for key in ["body", "data", "result", "content"] {
                let Some(inner) = map.get(key) else {
                    continue;
                };
                if let Some(found) = find_payload(inner) {
                    return Some(found);
                }
            }
            None
        }
        serde_json::Value::String(_) => None,
        _ => None,
    }
}

fn json_u64(value: Option<&serde_json::Value>) -> u64 {
    match value {
        Some(serde_json::Value::Number(number)) => number.as_u64().unwrap_or(0),
        Some(serde_json::Value::String(text)) => text.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn json_string(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn resolve_url(base: &str, path: &str) -> String {
    let path = path.trim();
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_owned();
    }
    let base = base.trim_end_matches('/');
    if let Some(stripped) = path.strip_prefix('/') {
        if let Some(scheme) = base.find("://") {
            let rest = &base[scheme + 3..];
            let host = rest.split('/').next().unwrap_or(rest);
            return format!("{}://{}/{}", &base[..scheme], host, stripped);
        }
    }
    format!("{base}/{path}")
}

fn parse_manifest(text: &str, default_base: &str) -> Result<UpdateManifest, String> {
    let mut root: serde_json::Value =
        serde_json::from_str(text).map_err(|err| format!("版本信息不是有效 JSON：{err}"))?;
    // The API hub returns `head.status = 1` on success and `0` on upstream
    // failure, so trust the payload first and use `head.errorMsg` only when
    // no manifest can be found.
    let head_error = root.get("head").and_then(|head| {
        let message = json_string(head.get("errorMsg"));
        let code = json_string(head.get("errorCode"));
        if !message.is_empty() {
            Some(message)
        } else if !code.is_empty() {
            Some(format!("版本服务返回错误 {code}"))
        } else {
            None
        }
    });
    // Some version APIs wrap the manifest JSON as an escaped string inside
    // `body`/`data`; unwrap up to a few layers before searching for fields.
    for _ in 0..4 {
        if let serde_json::Value::String(inner) = &root {
            root = serde_json::from_str(inner)
                .map_err(|err| format!("版本信息不是有效 JSON：{err}"))?;
        } else {
            break;
        }
    }
    for key in ["body", "data", "result", "content"] {
        if let Some(inner) = root.get(key).and_then(serde_json::Value::as_str) {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(inner) {
                root = parsed;
                break;
            }
        }
    }
    let payload = find_payload(&root)
        .ok_or_else(|| head_error.unwrap_or_else(|| "版本服务返回的内容缺少版本信息".to_owned()))?;
    let version = json_string(payload.get("version"));
    if version.is_empty() {
        return Err("版本信息缺少 version 字段".to_owned());
    }
    let file = {
        let name = json_string(payload.get("file"));
        if name.is_empty() {
            "FerriteSetup.exe".to_owned()
        } else {
            name
        }
    };
    let url_text = {
        let direct = json_string(payload.get("installerUrl"));
        if !direct.is_empty() {
            direct
        } else {
            let legacy = json_string(payload.get("url"));
            if !legacy.is_empty() {
                legacy
            } else {
                let dw = json_string(payload.get("dwUrl"));
                if !dw.is_empty() {
                    dw
                } else {
                    file
                }
            }
        }
    };
    let installer_url = resolve_url(default_base, &url_text);
    let installer_sha256 = {
        let value = json_string(payload.get("installerSha256"));
        if value.is_empty() {
            json_string(payload.get("sha256"))
        } else {
            value
        }
    };
    if installer_sha256.is_empty() {
        return Err("版本信息缺少安装包校验值 sha256".to_owned());
    }
    let installer_size = {
        let value = json_u64(payload.get("installerSize"));
        if value == 0 {
            json_u64(payload.get("size"))
        } else {
            value
        }
    };
    let portable_url = {
        let explicit = json_string(payload.get("portableUrl"));
        let portable_file = json_string(payload.get("portableFile"));
        if !explicit.is_empty() {
            Some(resolve_url(default_base, &explicit))
        } else if !portable_file.is_empty() {
            Some(resolve_url(default_base, &portable_file))
        } else {
            None
        }
    };
    let portable_sha256 = {
        let value = json_string(payload.get("portableSha256"));
        (!value.is_empty()).then_some(value)
    };
    let portable_size_value = json_u64(payload.get("portableSize"));
    Ok(UpdateManifest {
        version,
        build_time: json_string(payload.get("buildTime")),
        notes: json_string(payload.get("notes")),
        installer_url,
        installer_size,
        installer_sha256,
        portable_url,
        portable_size: (portable_size_value > 0).then_some(portable_size_value),
        portable_sha256,
    })
}

fn download_update(
    manifest: &UpdateManifest,
    progress: impl Fn(u64, u64),
) -> Result<PathBuf, String> {
    let bytes = http_get_bytes(&manifest.installer_url, MAX_UPDATE_BYTES, Some(&progress))?;
    if manifest.installer_size > 0 && bytes.len() as u64 != manifest.installer_size {
        return Err(format!(
            "安装包大小不匹配：期望 {} 字节，实际 {} 字节",
            manifest.installer_size,
            bytes.len()
        ));
    }
    let actual_sha = sha256_hex(&bytes);
    if !actual_sha.eq_ignore_ascii_case(&manifest.installer_sha256) {
        return Err(format!(
            "安装包校验失败：期望 {}，实际 {}",
            manifest.installer_sha256, actual_sha
        ));
    }
    let safe_version: String = manifest
        .version
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let dir = std::env::temp_dir().join("FerriteUpdate");
    fs::create_dir_all(&dir).map_err(|err| format!("无法创建更新目录：{err}"))?;
    let path = dir.join(format!("FerriteSetup-{safe_version}.exe"));
    fs::write(&path, &bytes).map_err(|err| format!("无法写入更新安装包：{err}"))?;
    Ok(path)
}

struct ParsedUrl {
    host: String,
    port: u16,
    path: String,
}

fn parse_http_url(url: &str) -> Result<ParsedUrl, String> {
    let Some(rest) = url.strip_prefix("http://") else {
        if url.starts_with("https://") {
            return Err("当前更新源仅支持 http:// 地址".to_owned());
        }
        return Err(format!("无效的更新地址：{url}"));
    };
    let (host_port, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if host_port.is_empty() {
        return Err(format!("无效的更新地址：{url}"));
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) => {
            let port = port
                .parse::<u16>()
                .map_err(|_| format!("无效的端口：{url}"))?;
            (host.to_owned(), port)
        }
        None => (host_port.to_owned(), 80),
    };
    Ok(ParsedUrl {
        host,
        port,
        path: path.to_owned(),
    })
}

fn connect_http(parsed: &ParsedUrl) -> Result<TcpStream, String> {
    let address = format!("{}:{}", parsed.host, parsed.port);
    let mut addresses = address
        .to_socket_addrs()
        .map_err(|err| format!("无法解析更新服务器 {address}：{err}"))?;
    let mut last_error = None;
    for socket_addr in addresses.by_ref() {
        match TcpStream::connect_timeout(&socket_addr, Duration::from_secs(10)) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
                return Ok(stream);
            }
            Err(err) => last_error = Some(err),
        }
    }
    Err(format!(
        "无法连接更新服务器 {address}：{}",
        last_error
            .map(|err| err.to_string())
            .unwrap_or_else(|| "无可用地址".to_owned())
    ))
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn decode_chunked(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let mut index = 0usize;
    loop {
        if index >= data.len() {
            return Err("分块响应提前结束".to_owned());
        }
        let line_end = data[index..]
            .windows(2)
            .position(|window| window == b"\r\n")
            .map(|offset| index + offset)
            .ok_or_else(|| "分块响应格式错误".to_owned())?;
        let size_line = String::from_utf8_lossy(&data[index..line_end]);
        let size_text = size_line.split(';').next().unwrap_or("").trim();
        let size =
            usize::from_str_radix(size_text, 16).map_err(|_| "分块响应长度无效".to_owned())?;
        index = line_end + 2;
        if size == 0 {
            break;
        }
        let end = index
            .checked_add(size)
            .filter(|end| *end <= data.len())
            .ok_or_else(|| "分块响应长度越界".to_owned())?;
        output.extend_from_slice(&data[index..end]);
        index = end + 2;
        if index > data.len() {
            return Err("分块响应格式错误".to_owned());
        }
    }
    Ok(output)
}

/// Performs a plain-HTTP GET with redirects, bounded size and optional
/// progress callback.
pub(crate) fn http_get_bytes(
    url: &str,
    max_bytes: usize,
    progress: Option<&dyn Fn(u64, u64)>,
) -> Result<Vec<u8>, String> {
    let mut current = url.to_owned();
    for _ in 0..5 {
        let parsed = parse_http_url(&current)?;
        let mut stream = connect_http(&parsed)?;
        let host_header = if parsed.port == 80 {
            parsed.host.clone()
        } else {
            format!("{}:{}", parsed.host, parsed.port)
        };
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Ferrite/{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            parsed.path,
            host_header,
            crate::app_version()
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|err| format!("请求更新服务器失败：{err}"))?;

        let mut buffer = Vec::new();
        let mut chunk = [0u8; 8192];
        let header_end;
        loop {
            let read = stream
                .read(&mut chunk)
                .map_err(|err| format!("读取更新响应失败：{err}"))?;
            if read == 0 {
                return Err("更新服务器在响应头结束前关闭了连接".to_owned());
            }
            buffer.extend_from_slice(&chunk[..read]);
            if buffer.len() > 64 * 1024 && find_header_end(&buffer).is_none() {
                return Err("更新响应头过大".to_owned());
            }
            if let Some(index) = find_header_end(&buffer) {
                header_end = index + 4;
                break;
            }
        }
        let header_text = String::from_utf8_lossy(&buffer[..header_end - 4]).into_owned();
        let mut lines = header_text.lines();
        let status_line = lines.next().unwrap_or("");
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| "更新服务器返回了无效响应".to_owned())?;
        let mut headers = std::collections::HashMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
            }
        }
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = headers
                .get("location")
                .ok_or_else(|| "重定向响应缺少 Location".to_owned())?;
            current = resolve_url(&current, location);
            continue;
        }
        if status != 200 {
            return Err(format!("更新服务器返回 HTTP {status}"));
        }
        let content_length = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok());
        if content_length.is_some_and(|length| length > max_bytes) {
            return Err(format!("响应内容超过上限（{} 字节）", max_bytes));
        }
        let chunked = headers
            .get("transfer-encoding")
            .is_some_and(|value| value.to_ascii_lowercase().contains("chunked"));
        let mut body = buffer[header_end..].to_vec();
        if let Some(length) = content_length {
            if body.len() > length {
                body.truncate(length);
            }
            while body.len() < length {
                let remaining = length - body.len();
                let read_len = remaining.min(chunk.len());
                let read = stream
                    .read(&mut chunk[..read_len])
                    .map_err(|err| format!("下载更新失败：{err}"))?;
                if read == 0 {
                    return Err("下载连接提前结束".to_owned());
                }
                body.extend_from_slice(&chunk[..read]);
                if let Some(callback) = progress {
                    callback(body.len() as u64, length as u64);
                }
            }
            if body.len() > max_bytes {
                return Err(format!("响应内容超过上限（{} 字节）", max_bytes));
            }
        } else {
            loop {
                let read = stream
                    .read(&mut chunk)
                    .map_err(|err| format!("下载更新失败：{err}"))?;
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..read]);
                if body.len() > max_bytes {
                    return Err(format!("响应内容超过上限（{} 字节）", max_bytes));
                }
                if let Some(callback) = progress {
                    callback(body.len() as u64, 0);
                }
            }
        }
        if chunked {
            body = decode_chunked(&body)?;
        }
        if body.len() > max_bytes {
            return Err(format!("响应内容超过上限（{} 字节）", max_bytes));
        }
        if let Some(callback) = progress {
            callback(
                body.len() as u64,
                content_length.unwrap_or(body.len()) as u64,
            );
        }
        return Ok(body);
    }
    Err("更新地址重定向次数过多".to_owned())
}

/// Computes the lowercase hexadecimal SHA-256 digest of `data`.
#[must_use]
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, chunk) in block.chunks_exact(4).enumerate() {
            w[index] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn version_comparison_handles_release_suffixes() {
        assert!(is_newer_version("0.1.1.20261231", "0.1.0"));
        assert!(is_newer_version("0.1.0.20261231", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0.20261231"));
        assert!(!is_newer_version("0.1.0.20261231", "0.1.0.20261231"));
        assert!(is_newer_version("v1.2.0", "1.1.9"));
    }

    #[test]
    fn manifest_parses_flat_and_wrapped_json() {
        let flat = r#"{
            "product":"ferrite",
            "version":"0.1.1.20261231",
            "buildTime":"2026-12-31T10:00:00+08:00",
            "file":"FerriteSetup.exe",
            "size":1234,
            "sha256":"aaaa",
            "notes":"修复文件关联",
            "dwUrl":"http://dw.ourbore.com:8881/ferrite/FerriteSetup.exe",
            "portableFile":"ferrite-portable.zip"
        }"#;
        let manifest = parse_manifest(flat, "http://dw.ourbore.com:8881/ferrite").expect("flat");
        assert_eq!(manifest.version, "0.1.1.20261231");
        assert_eq!(manifest.installer_size, 1234);
        assert_eq!(manifest.installer_sha256, "aaaa");
        assert!(manifest
            .installer_url
            .ends_with("/ferrite/FerriteSetup.exe"));
        assert!(manifest
            .portable_url
            .as_deref()
            .is_some_and(|url| url.ends_with("/ferrite/ferrite-portable.zip")));

        let inner = flat.replace('\n', "");
        let wrapped = serde_json::json!({
            "head": {"status": 0},
            "body": inner
        })
        .to_string();
        let parsed = parse_manifest(&wrapped, "http://example.test/ferrite").expect("wrapped");
        assert_eq!(parsed.version, "0.1.1.20261231");

        let body_object = serde_json::json!({
            "head": {"status": 0},
            "body": serde_json::from_str::<serde_json::Value>(&inner).unwrap()
        })
        .to_string();
        let parsed_obj =
            parse_manifest(&body_object, "http://example.test/ferrite").expect("object body");
        assert_eq!(parsed_obj.installer_sha256, "aaaa");

        // Actual API hub success shape: status=1, empty error fields.
        let live_shape = serde_json::json!({
            "head": {"status": 1, "errorCode": "", "errorMsg": ""},
            "body": {
                "product": "ferrite",
                "version": "0.1.1.20261231",
                "installerUrl": "http://dw.ourbore.com:8881/ferrite/FerriteSetup.exe",
                "installerSize": 4461345,
                "installerSha256": "a71c6bd2",
                "portableUrl": "http://dw.ourbore.com:8881/ferrite/ferrite-portable.zip",
                "notes": "line1\nline2"
            }
        })
        .to_string();
        let parsed_live =
            parse_manifest(&live_shape, "http://example.test/ferrite").expect("live shape");
        assert_eq!(parsed_live.version, "0.1.1.20261231");
        assert_eq!(parsed_live.installer_size, 4461345);
        assert_eq!(parsed_live.notes, "line1\nline2");
    }

    #[test]
    fn manifest_reports_api_errors_and_missing_hash() {
        let error = r#"{"head":{"status":1,"errorMsg":"404 Not Found"},"body":""}"#;
        assert!(parse_manifest(error, "http://x/ferrite")
            .expect_err("error")
            .contains("404"));
        let missing_hash = r#"{"version":"1.0.0","url":"http://x/FerriteSetup.exe"}"#;
        assert!(parse_manifest(missing_hash, "http://x/ferrite").is_err());
    }

    #[test]
    fn http_url_parsing_and_url_resolution() {
        let parsed =
            parse_http_url("http://dw.ourbore.com:8881/ferrite/version.json").expect("parse");
        assert_eq!(parsed.host, "dw.ourbore.com");
        assert_eq!(parsed.port, 8881);
        assert_eq!(parsed.path, "/ferrite/version.json");
        assert_eq!(
            resolve_url(
                "http://dw.ourbore.com:8881/ferrite",
                "/ferrite/FerriteSetup.exe"
            ),
            "http://dw.ourbore.com:8881/ferrite/FerriteSetup.exe"
        );
        assert_eq!(
            resolve_url("http://dw.ourbore.com:8881/ferrite", "FerriteSetup.exe"),
            "http://dw.ourbore.com:8881/ferrite/FerriteSetup.exe"
        );
    }
}
