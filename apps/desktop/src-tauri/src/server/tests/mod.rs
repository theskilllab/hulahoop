//! The probe against hand-made listeners, and `ensure` against the real
//! `hulahoop` binary that `just shell-check` builds first.

use super::ensure;
use super::probe::answers;
use std::cell::Cell;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const TOKEN: &str = "probe-token";

/// The workspace's debug build; `scripts/shell-check.sh` builds it before the
/// shell's tests run.
fn binary() -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/hulahoop");
    assert!(
        path.exists(),
        "{} is missing: run `just shell-check`, which builds it first",
        path.display()
    );
    path
}

/// A data folder of its own for each test, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = env::temp_dir().join(format!("hulahoop-shell-{}-{name}", process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn connection(&self) -> PathBuf {
        self.0.join("connection.json")
    }

    fn names(&self, port: u16) {
        let body = format!(
            r#"{{"port":{port},"url":"http://127.0.0.1:{port}","token":"{TOKEN}","pid":1}}"#
        );
        fs::write(self.connection(), body).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A port that was free a moment ago and has nothing listening on it now.
fn dead_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A listener that answers one request with `status` and hands back what it
/// received.
fn answering(status: &'static str) -> (u16, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let request = read_request(&mut stream);
        let body = r#"{"data":{"__typename":"QueryRoot"}}"#;
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(reply.as_bytes());
        let _ = sent.send(request);
    });
    (port, received)
}

fn read_request(stream: &mut TcpStream) -> String {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut seen = Vec::new();
    let mut buffer = [0u8; 4096];
    while let Ok(count) = stream.read(&mut buffer) {
        if count == 0 {
            break;
        }
        seen.extend_from_slice(&buffer[..count]);
        let text = String::from_utf8_lossy(&seen);
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text[..end]
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            if seen.len() >= end + 4 + length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&seen).into_owned()
}

fn serve(folder: &Folder) -> Result<Child, String> {
    Command::new(binary())
        .args(["serve", "--data-dir", &folder.0.to_string_lossy()])
        .env("HULAHOOP_DATA", &folder.0)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())
}

fn stop(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// A real server already up on `folder`, the way `just dev` leaves one.
fn running_server(folder: &Folder) -> Child {
    let child = serve(folder).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !folder.connection().exists() {
        assert!(
            Instant::now() < deadline,
            "the test server wrote no connection.json in 30s"
        );
        thread::sleep(Duration::from_millis(100));
    }
    // The file is written once the port is bound; give the router a moment.
    thread::sleep(Duration::from_millis(300));
    child
}

fn port_in(folder: &Folder) -> u64 {
    let raw = fs::read_to_string(folder.connection()).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    value["port"].as_u64().unwrap()
}

#[test]
fn the_probe_takes_a_200_with_the_token_as_an_answer() {
    let folder = Folder::new("probe-200");
    let (port, received) = answering("200 OK");
    folder.names(port);
    assert!(answers(&folder.0));
    let request = received.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(request.starts_with("POST /graphql "), "{request}");
    let authorised = request
        .lines()
        .any(|line| line.eq_ignore_ascii_case(&format!("authorization: Bearer {TOKEN}")));
    assert!(authorised, "{request}");
}

#[test]
fn the_probe_falls_back_to_the_port_when_the_file_has_no_url() {
    let folder = Folder::new("probe-port-only");
    let (port, _received) = answering("200 OK");
    fs::write(
        folder.connection(),
        format!(r#"{{"port":{port},"token":"{TOKEN}"}}"#),
    )
    .unwrap();
    assert!(answers(&folder.0));
}

#[test]
fn the_probe_refuses_a_401() {
    let folder = Folder::new("probe-401");
    let (port, _received) = answering("401 Unauthorized");
    folder.names(port);
    assert!(!answers(&folder.0));
}

#[test]
fn the_probe_refuses_a_port_nothing_listens_on() {
    let folder = Folder::new("probe-dead");
    folder.names(dead_port());
    assert!(!answers(&folder.0));
}

#[test]
fn the_probe_gives_up_on_a_server_that_never_answers() {
    let folder = Folder::new("probe-silent");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    folder.names(listener.local_addr().unwrap().port());
    let held = thread::spawn(move || {
        let accepted = listener.accept();
        thread::sleep(Duration::from_secs(5));
        drop(accepted);
    });
    let started = Instant::now();
    assert!(!answers(&folder.0));
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    drop(held);
}

#[test]
fn the_probe_refuses_a_missing_or_broken_file() {
    let folder = Folder::new("probe-files");
    assert!(!answers(&folder.0));
    fs::write(folder.connection(), "not json").unwrap();
    assert!(!answers(&folder.0));
    let (port, _received) = answering("200 OK");
    fs::write(
        folder.connection(),
        format!(r#"{{"port":{port},"url":"http://127.0.0.1:{port}"}}"#),
    )
    .unwrap();
    assert!(!answers(&folder.0), "a file without a token is no answer");
}

#[test]
fn a_stale_connection_file_is_replaced_by_a_server_the_shell_starts() {
    let folder = Folder::new("ensure-stale");
    let stale = dead_port();
    folder.names(stale);
    let child = ensure(&folder.0, || serve(&folder)).expect("the server should start");
    let child = child.expect("a stale file must not stop the shell from starting its server");
    assert_ne!(
        port_in(&folder),
        u64::from(stale),
        "connection.json still names the dead port"
    );
    assert!(
        answers(&folder.0),
        "the new server does not answer with its token"
    );
    stop(child);
}

#[test]
fn a_server_that_already_answers_is_left_alone() {
    let folder = Folder::new("ensure-running");
    let running = running_server(&folder);
    let before = fs::read(folder.connection()).unwrap();
    let started = Cell::new(false);
    let result = ensure(&folder.0, || {
        started.set(true);
        serve(&folder)
    });
    let after = fs::read(folder.connection()).unwrap();
    stop(running);
    assert!(
        matches!(result, Ok(None)),
        "{:?}",
        result.map(|child| child.map(|c| c.id()))
    );
    assert!(!started.get(), "a second server was started");
    assert_eq!(before, after, "connection.json was touched");
}

#[test]
fn a_server_that_exits_at_once_is_an_error_and_leaves_no_file() {
    let folder = Folder::new("ensure-exits");
    folder.names(dead_port());
    let started = Instant::now();
    let result = ensure(&folder.0, || {
        Command::new("false")
            .spawn()
            .map_err(|error| error.to_string())
    });
    assert!(
        result.is_err(),
        "a server that stopped at once was taken as started"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert!(!folder.connection().exists());
}

#[test]
fn a_server_that_cannot_be_started_is_an_error_and_the_stale_file_goes() {
    let folder = Folder::new("ensure-no-start");
    folder.names(dead_port());
    let result = ensure(&folder.0, || Err("no binary".to_string()));
    assert_eq!(result.err().as_deref(), Some("no binary"));
    assert!(!folder.connection().exists());
}
