//! Whether the server named in `connection.json` answers a request carrying
//! its token.
//!
//! The request is written by hand over a `TcpStream`: one request at start-up
//! does not justify an HTTP client in the shell's dependencies.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const BODY: &str = r#"{"query":"{__typename}"}"#;

/// True only when the server that `data_dir/connection.json` names answers a
/// GraphQL request with its token within a short time.
///
/// The token matters: `/health` needs none, so any Hulahoop server that took
/// over a reused port would pass it, and a `401` means just that.
pub fn answers(data_dir: &Path) -> bool {
    let Some((address, token)) = read_connection(data_dir) else {
        return false;
    };
    status_line(&address, &token).is_some_and(|line| line.starts_with("HTTP/1.1 200"))
}

/// The address and token the file names; `None` for a missing, broken or
/// tokenless file.
fn read_connection(data_dir: &Path) -> Option<(String, String)> {
    let raw = fs::read_to_string(data_dir.join("connection.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let token = value["token"].as_str()?.to_string();
    let address = match value["url"]
        .as_str()
        .and_then(|url| url.strip_prefix("http://"))
    {
        Some(rest) => rest.trim_end_matches('/').to_string(),
        None => format!("127.0.0.1:{}", value["port"].as_u64()?),
    };
    Some((address, token))
}

/// The first line of the answer to the probe request, or `None` when there was
/// no answer in time.
fn status_line(address: &str, token: &str) -> Option<String> {
    let socket: SocketAddr = address.to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&socket, CONNECT_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(IO_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).ok()?;
    let request = format!(
        "POST /graphql HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut head = [0u8; 64];
    let mut seen = Vec::new();
    while !seen.contains(&b'\n') && seen.len() < 512 {
        let count = stream.read(&mut head).ok()?;
        if count == 0 {
            break;
        }
        seen.extend_from_slice(&head[..count]);
    }
    let text = String::from_utf8_lossy(&seen);
    text.lines().next().map(str::to_string)
}
