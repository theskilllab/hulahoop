//! Running a command and stopping it: process groups, output lines and kills.

use super::*;
use crate::resources;
use nix::unistd;
use std::fs::OpenOptions;
use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::{fs, io};
use tokio::task::JoinHandle;

/// Aborts the task when dropped, so a run that panics does not leave its
/// keepalive heartbeating for it forever.
pub(super) struct AbortOnDrop(pub(super) JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Serializes run-log line writes across the stdout and stderr readers.
pub(super) static LOG_WRITE: Mutex<()> = Mutex::new(());

/// Reads `stream` line by line, appending each to `log` as `[label] line`, and
/// returns the lines.
pub(super) fn collect_lines(stream: impl io::Read, label: &str, log: Option<&Path>) -> String {
    use std::io::Write;
    let mut collected = String::new();
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        collected.push_str(&line);
        collected.push('\n');
        let Some(path) = log else { continue };
        // One formatted buffer under a lock, so the two streams never
        // interleave inside a line.
        let _held = LOG_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = file.write_all(format!("[{label}] {line}\n").as_bytes());
        }
    }
    collected
}

/// Runs `argv` in its own process group until it exits or its time is up.
/// For a run (`watch`), the group is the run's while it lasts: sampled into
/// the run's measures, and killed when the server stops the run.
pub(super) fn run_command(
    cwd: &Path,
    argv: &[&str],
    timeout_minutes: i64,
    log: Option<&Path>,
    watch: Option<&RunWatch>,
    confine: Option<&Confinement>,
) -> Result<Outcome> {
    let mut command = match confine {
        Some(confine) => confine.command(cwd, argv[0], &argv[1..])?,
        None => {
            let mut command = Command::new(argv[0]);
            command.args(&argv[1..]).current_dir(cwd);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                command.process_group(0);
            }
            command
        }
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(watch) = watch {
        watch.meter.enter_group(&mut command);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("running {argv:?}"))?;
    resources::prefer_as_oom_victim(child.id());
    let pid = child.id() as i64;
    if let Some(watch) = watch {
        watch.enter(pid);
        watch.meter.sample(pid);
    }

    // Both pipes are drained at once: a child that fills one while the other
    // is unread would block forever.
    if let Some(path) = log {
        let _ = fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    }
    let drain = |stream: Option<Box<dyn io::Read + Send>>, label: &'static str| {
        let log_path = log.map(Path::to_path_buf);
        thread::spawn(move || {
            stream
                .map(|stream| collect_lines(stream, label, log_path.as_deref()))
                .unwrap_or_default()
        })
    };
    let stdout_reader = drain(child.stdout.take().map(|s| Box::new(s) as Box<_>), "stdout");
    let stderr_reader = drain(child.stderr.take().map(|s| Box::new(s) as Box<_>), "stderr");

    let deadline = Instant::now() + Duration::from_secs((timeout_minutes as u64) * 60);
    let sample_every = Duration::from_secs(hulahoop_core::HEARTBEAT_INTERVAL_SECS as u64);
    let mut next_sample = Instant::now() + sample_every;
    let mut timed_out = false;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() > deadline {
                    timed_out = true;
                    match watch {
                        Some(watch) => kill_run(pid, &watch.meter),
                        None => kill_group(pid),
                    }
                }
                if let Some(watch) = watch.filter(|_| Instant::now() >= next_sample) {
                    watch.meter.sample(pid);
                    next_sample = Instant::now() + sample_every;
                }
                thread::sleep(Duration::from_millis(200));
            }
            Err(error) => {
                if let Some(watch) = watch {
                    watch.leave();
                }
                return Err(error.into());
            }
        }
    };
    if let Some(watch) = watch {
        watch.leave();
    }
    let mut output = stdout_reader.join().unwrap_or_default();
    output.push_str(&stderr_reader.join().unwrap_or_default());
    Ok(Outcome {
        exit_code: exit.and_then(|status| status.code()).map(i64::from),
        timed_out,
        error: if timed_out {
            Some(format!(
                "`{}` did not finish within {timeout_minutes} minutes",
                argv.join(" ")
            ))
        } else {
            None
        },
        final_text: output,
        ..Default::default()
    })
}

pub(super) fn kill_group(pgid: i64) {
    kill_groups(&[pgid]);
}

/// Stops a run: the agent's group `pgid` and every other group its processes
/// were last seen in. A harness starts each command it runs in a group of its
/// own, so signalling the agent's group alone leaves a build running with
/// nothing waiting for it.
pub(super) fn kill_run(pgid: i64, meter: &Meter) {
    kill_groups(&run_groups(pgid, &meter.groups()));
}

/// The groups to signal for a run: the agent's first, then the others, never
/// the runner's own group or a system one.
pub(super) fn run_groups(pgid: i64, seen: &[i64]) -> Vec<i64> {
    #[cfg(unix)]
    let own = unistd::getpgrp().as_raw() as i64;
    #[cfg(not(unix))]
    let own = 0;
    let mut groups = vec![pgid];
    for group in seen {
        if *group > 1 && *group != own && !groups.contains(group) {
            groups.push(*group);
        }
    }
    groups.retain(|group| *group > 1 && *group != own);
    groups
}

pub(super) fn kill_groups(groups: &[i64]) {
    #[cfg(unix)]
    {
        use nix::sys::signal::{killpg, Signal};
        use nix::unistd::Pid;
        for pgid in groups {
            let _ = killpg(Pid::from_raw(*pgid as i32), Signal::SIGTERM);
        }
        thread::sleep(Duration::from_secs(2));
        for pgid in groups {
            let _ = killpg(Pid::from_raw(*pgid as i32), Signal::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = groups;
    }
}
