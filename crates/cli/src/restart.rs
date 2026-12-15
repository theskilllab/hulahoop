//! `hulahoop up` restarting as the binary now at its path, on `SIGUSR1`, and
//! what `hulahoop update` needs to find and ask that `up`.
//!
//! The restart is an `exec`, so `up` keeps its process id, its terminal and
//! whatever supervises it. `SIGHUP` is not used: a closed terminal sends it.

use anyhow::{anyhow, Context, Error, Result};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{env, fs, process};
use tokio::signal::unix;
use tokio::signal::unix::SignalKind;

#[cfg(test)]
mod tests;

/// The name of the file that says which process is `up`.
const PID_FILE: &str = "up.pid";

/// Set once `SIGUSR1` arrived.
static ASKED: AtomicBool = AtomicBool::new(false);

/// Starts watching `SIGUSR1`. Called first in `up`: a process without a
/// handler for it is killed by it, and a restart asked for during the start
/// must be kept until the loop can act on it.
pub fn watch() -> Result<()> {
    let mut stream = unix::signal(SignalKind::user_defined1()).context("watching SIGUSR1")?;
    tokio::spawn(async move {
        while stream.recv().await.is_some() {
            ASKED.store(true, Ordering::SeqCst);
        }
    });
    Ok(())
}

/// Whether a restart was asked for.
pub fn asked() -> bool {
    ASKED.load(Ordering::SeqCst)
}

/// How `up` was started, recorded before anything can replace the file: on
/// Linux the executable's path reads `… (deleted)` once a new file was
/// renamed over it.
pub struct Started {
    exe: PathBuf,
    args: Vec<String>,
}

impl Started {
    /// This executable, and `args`, the arguments after `up`.
    pub fn now(args: &[String]) -> Result<Started> {
        let exe = env::current_exe().context("locating this executable")?;
        Ok(Started {
            exe,
            args: args.to_vec(),
        })
    }
}

/// `<data dir>/up.pid` while `up` runs its server; removed when dropped, so
/// every way out of `up` removes it.
pub struct PidFile {
    path: PathBuf,
}

impl PidFile {
    /// Writes this process's id into `data_dir`.
    pub fn write(data_dir: &Path) -> Result<PidFile> {
        let path = data_dir.join(PID_FILE);
        fs::write(&path, process::id().to_string())
            .with_context(|| format!("writing {}", path.display()))?;
        Ok(PidFile { path })
    }
}

impl Drop for PidFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// What `up` holds while it runs, given up by the restart.
pub struct Running<'a> {
    /// The server child.
    pub server: &'a mut Child,
    /// The runner child.
    pub runner: &'a mut Child,
    /// The server's connection file.
    pub connection: &'a Path,
    /// `up.pid`.
    pub pid_file: PidFile,
}

/// Stops both children as Ctrl-C does, removes the connection file and
/// `up.pid`, and `exec`s `started`. Returns only when the `exec` failed,
/// with why.
pub fn again(started: &Started, running: Running) -> Error {
    let _ = running.runner.kill();
    let _ = running.server.kill();
    let _ = running.runner.wait();
    let _ = running.server.wait();
    let _ = fs::remove_file(running.connection);
    // `exec` runs no destructors.
    drop(running.pid_file);
    tracing::info!(exe = %started.exe.display(), "restarting");
    let error = Command::new(&started.exe)
        .arg("up")
        .args(&started.args)
        .exec();
    anyhow!(error).context(format!("restarting as {}", started.exe.display()))
}

/// The `up` that started the server `server_pid` serving `data_dir`: the
/// process `up.pid` names, when it is alive and the server's parent. A stale
/// file can name an unrelated process, which a signal would kill.
pub fn up_of(data_dir: &Path, server_pid: i64) -> Option<u32> {
    let text = fs::read_to_string(data_dir.join(PID_FILE)).ok()?;
    let pid: u32 = text.trim().parse().ok()?;
    if !alive(pid) {
        return None;
    }
    let server = u32::try_from(server_pid).ok()?;
    (parent_of(server)? == pid).then_some(pid)
}

/// Whether a process `pid` exists.
pub fn alive(pid: u32) -> bool {
    kill("-0", pid)
}

/// Sends `SIGUSR1` to `pid`; whether it was delivered.
pub fn ask(pid: u32) -> bool {
    kill("-USR1", pid)
}

fn kill(signal: &str, pid: u32) -> bool {
    Command::new("kill")
        .args([signal, &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The parent of `pid`: from `/proc` where there is one, else from `ps`
/// (macOS).
fn parent_of(pid: u32) -> Option<u32> {
    let proc_dir = Path::new("/proc");
    if proc_dir.is_dir() {
        let stat = fs::read_to_string(proc_dir.join(pid.to_string()).join("stat")).ok()?;
        return parent_in_stat(&stat);
    }
    let output = Command::new("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

/// The parent's id in a `/proc/<pid>/stat` line. The command name may hold
/// spaces and parentheses, so the fields are read after its last `)`.
fn parent_in_stat(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}
