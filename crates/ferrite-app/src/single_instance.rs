//! Loopback single-instance forwarding so files opened via the shell (file
//! association, "Open With", double-click) land as tabs in the running editor.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

pub(crate) enum InstanceStart {
    /// This process owns the listener; requests arrive on the channel.
    Server(Receiver<Vec<PathBuf>>),
    /// Files (or an activation request) were forwarded to an existing window.
    Forwarded,
    /// Could not listen or connect (for example `--new-window`); run normally.
    Standalone,
}

fn instance_port() -> u16 {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    let mut hash: u32 = 2_166_136_261;
    for byte in domain.bytes().chain(user.bytes()) {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    42000 + (hash % 15000) as u16
}

fn encode_request(files: &[PathBuf]) -> String {
    let items: Vec<String> = files
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    serde_json::json!({ "files": items }).to_string()
}

fn decode_request(text: &str) -> Option<Vec<PathBuf>> {
    let value: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let files = value.get("files")?.as_array()?;
    let mut paths = Vec::with_capacity(files.len());
    for item in files {
        let path = item.as_str()?;
        if !path.is_empty() {
            paths.push(PathBuf::from(path));
        }
    }
    Some(paths)
}

/// Attempts to become the primary instance, or forwards `files` to the
/// already-running instance.
pub(crate) fn start(files: &[PathBuf], force_new_window: bool) -> InstanceStart {
    if force_new_window {
        return InstanceStart::Standalone;
    }
    let port = instance_port();
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(_) => {
            let request = format!("{}\n", encode_request(files));
            let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(2))
            else {
                return InstanceStart::Standalone;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            if stream.write_all(request.as_bytes()).is_err() {
                return InstanceStart::Standalone;
            }
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let mut reply = String::new();
            let _ = stream.read_to_string(&mut reply);
            if reply.trim() == "OK" {
                return InstanceStart::Forwarded;
            }
            return InstanceStart::Standalone;
        }
    };
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("ferrite-single-instance".to_owned())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut request = String::new();
                if stream.read_to_string(&mut request).is_err() {
                    continue;
                }
                let Some(files) = decode_request(&request) else {
                    continue;
                };
                if sender.send(files).is_err() {
                    break;
                }
                let _ = stream.write_all(b"OK\n");
            }
        })
        .ok();
    InstanceStart::Server(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrip_preserves_paths() {
        let paths = vec![PathBuf::from(r"D:\docs\a b.txt"), PathBuf::from("notes.md")];
        let encoded = encode_request(&paths);
        assert_eq!(decode_request(&encoded), Some(paths));
        assert_eq!(decode_request("{}"), None);
        assert_eq!(decode_request("not json"), None);
    }
}
