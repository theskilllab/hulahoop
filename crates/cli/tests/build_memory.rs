//! Acceptance tests for building and testing Hulahoop in less memory.
//!
//! Three things are held here. `scripts/measure-memory.sh` keeps the figures
//! the task reports: one line per run in `.hulahoop/measure/results.tsv`, and
//! a fuse that ends the measured build before the runner's memory guard stops
//! the whole turn. The dev profile in the root `Cargo.toml` carries line tables
//! for our crates and no debug information for dependencies, and leaves the
//! release build alone. And a failing test still names its file and line,
//! both in the panic message and in a backtrace through our own code.

use std::backtrace::Backtrace;
use std::panic::{self, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};
use std::{env, fs, process};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn script() -> PathBuf {
    let path = repo_root().join("scripts/measure-memory.sh");
    assert!(path.is_file(), "scripts/measure-memory.sh exists");
    path
}

/// A scratch directory the script runs in, so its `.hulahoop/measure/` and
/// `du -sk target` land here and not in the checkout.
fn work_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-build-memory-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("target")).unwrap();
    fs::write(dir.join("target/filler"), vec![7u8; 256 * 1024]).unwrap();
    dir
}

fn measure(dir: &Path, fuse_kib: Option<u64>, label: &str, command: &[&str]) -> Output {
    let mut cmd = Command::new("bash");
    cmd.arg(script()).arg(label).arg("--").args(command);
    cmd.current_dir(dir);
    cmd.env_remove("MEASURE_FUSE_KIB");
    if let Some(kib) = fuse_kib {
        cmd.env("MEASURE_FUSE_KIB", kib.to_string());
    }
    cmd.output().unwrap()
}

#[cfg(target_os = "linux")]
/// The columns the plan fixes for one line of `results.tsv`.
#[derive(Debug)]
struct Measured {
    label: String,
    status: String,
    exit_code: i32,
    wall_seconds: f64,
    peak_tree_rss_kib: u64,
    min_mem_available_kib: u64,
    start_mem_available_kib: u64,
    target_kib: u64,
}

#[cfg(target_os = "linux")]
fn parse_result(line: &str) -> Measured {
    let cols: Vec<&str> = line.trim_end().split('\t').collect();
    assert_eq!(
        cols.len(),
        8,
        "results.tsv line has 8 tab-separated columns: {line:?}"
    );
    let num = |i: usize| -> u64 {
        cols[i]
            .parse()
            .unwrap_or_else(|_| panic!("column {i} is a whole number: {line:?}"))
    };
    Measured {
        label: cols[0].to_string(),
        status: cols[1].to_string(),
        exit_code: cols[2].parse().expect("exit_code is a number"),
        wall_seconds: cols[3].parse().expect("wall_seconds is a number"),
        peak_tree_rss_kib: num(4),
        min_mem_available_kib: num(5),
        start_mem_available_kib: num(6),
        target_kib: num(7),
    }
}

#[cfg(target_os = "linux")]
fn results(dir: &Path) -> Vec<Measured> {
    let text = fs::read_to_string(dir.join(".hulahoop/measure/results.tsv"))
        .expect(".hulahoop/measure/results.tsv is written in the working directory");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(parse_result)
        .collect()
}

#[cfg(target_os = "linux")]
fn mem_available_kib() -> u64 {
    let meminfo = fs::read_to_string("/proc/meminfo").unwrap();
    let line = meminfo
        .lines()
        .find(|l| l.starts_with("MemAvailable:"))
        .unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn a_finished_command_leaves_one_ok_line_and_its_samples() {
    let dir = work_dir("probe");
    let out = measure(&dir, None, "probe", &["sleep", "2"]);
    assert!(
        out.status.success(),
        "script exits 0 with sleep's exit code: {out:?}"
    );

    let lines = results(&dir);
    assert_eq!(lines.len(), 1, "one results.tsv line per run");
    let r = &lines[0];
    assert_eq!(r.label, "probe");
    assert_eq!(r.status, "ok");
    assert_eq!(r.exit_code, 0);
    assert!(
        r.wall_seconds >= 1.5,
        "wall time covers the 2 s sleep: {r:?}"
    );
    assert!(
        r.peak_tree_rss_kib > 0,
        "the sleeping process is counted: {r:?}"
    );
    assert!(r.min_mem_available_kib > 0, "{r:?}");
    assert!(
        r.min_mem_available_kib <= r.start_mem_available_kib,
        "the lowest MemAvailable is not above the first: {r:?}"
    );
    assert!(
        r.target_kib >= 256,
        "target/ size comes from du -sk target: {r:?}"
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("probe\tok\t0\t"),
        "the same line is printed: {stdout}"
    );

    let log = fs::read_to_string(dir.join(".hulahoop/measure/probe.log"))
        .expect("samples go to .hulahoop/measure/<label>.log");
    let samples: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    assert!(samples.len() >= 2, "a sample every 0.5 s over 2 s: {log}");
    for sample in samples {
        let fields: Vec<&str> = sample.split_whitespace().collect();
        assert_eq!(
            fields.len(),
            3,
            "seconds tree_rss_kib mem_available_kib: {sample:?}"
        );
        for field in fields {
            field
                .parse::<f64>()
                .unwrap_or_else(|_| panic!("sample field is a number: {sample:?}"));
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_failing_command_is_recorded_as_failed_with_its_exit_code() {
    let dir = work_dir("failed");
    let out = measure(&dir, None, "broken", &["sh", "-c", "exit 3"]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "script exits with the command's code: {out:?}"
    );
    let lines = results(&dir);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].status, "failed");
    assert_eq!(lines[0].exit_code, 3);
}

#[cfg(target_os = "linux")]
#[test]
fn runs_append_to_the_same_results_file() {
    let dir = work_dir("append");
    measure(&dir, None, "first", &["true"]);
    measure(&dir, None, "second", &["true"]);
    let labels: Vec<String> = results(&dir).into_iter().map(|r| r.label).collect();
    assert_eq!(
        labels,
        ["first", "second"],
        "a later run does not overwrite an earlier one"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_fuse_ends_the_command_when_memory_runs_low() {
    let dir = work_dir("fuse");
    let above_available = mem_available_kib() * 4;
    let started = Instant::now();
    // The child of `sh` must be ended too: the fuse walks the whole tree.
    let out = measure(
        &dir,
        Some(above_available),
        "fused",
        &["sh", "-c", "sleep 60; true"],
    );
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(20),
        "the fuse ends the command instead of waiting for it: took {took:?}"
    );
    assert!(
        !out.status.success(),
        "an aborted run does not exit 0: {out:?}"
    );
    let lines = results(&dir);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].label, "fused");
    assert_eq!(lines[0].status, "aborted");
}

#[cfg(not(target_os = "linux"))]
#[test]
fn the_script_refuses_a_system_without_proc() {
    let dir = work_dir("not-linux");
    let out = measure(&dir, None, "probe", &["true"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "Linux only, exit 2 elsewhere: {out:?}"
    );
}

/// The lines of one `[section]` of the root `Cargo.toml`, comments dropped.
fn manifest_section(name: &str) -> Option<Vec<String>> {
    let text = fs::read_to_string(repo_root().join("Cargo.toml")).unwrap();
    let header = format!("[{name}]");
    let mut lines = text.lines().map(str::trim);
    lines.find(|l| *l == header)?;
    Some(
        lines
            .take_while(|l| !l.starts_with('['))
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect(),
    )
}

#[test]
fn our_crates_build_with_line_tables_only() {
    let dev = manifest_section("profile.dev").expect("Cargo.toml has a [profile.dev] table");
    assert!(
        dev.iter().any(|l| l == "debug = \"line-tables-only\""),
        "[profile.dev] sets debug = \"line-tables-only\": {dev:?}"
    );
}

#[test]
fn dependencies_build_without_debug_information() {
    let deps = manifest_section("profile.dev.package.\"*\"")
        .expect("Cargo.toml has a [profile.dev.package.\"*\"] table");
    assert!(
        deps.iter().any(|l| l == "debug = false"),
        "[profile.dev.package.\"*\"] sets debug = false: {deps:?}"
    );
}

#[test]
fn the_release_build_is_left_alone() {
    let text = fs::read_to_string(repo_root().join("Cargo.toml")).unwrap();
    assert!(
        !text
            .lines()
            .any(|l| l.trim().starts_with("[profile.release")),
        "Cargo.toml sets nothing for the release profile"
    );
    let config = repo_root().join(".cargo/config.toml");
    if let Ok(text) = fs::read_to_string(config) {
        assert!(
            !text.lines().any(|l| l.trim().starts_with("[profile")),
            ".cargo/config.toml changes no profile: {text}"
        );
    }
}

#[test]
fn a_panic_reports_its_file_and_line() {
    let seen: Arc<Mutex<Option<(String, u32)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    panic::set_hook(Box::new(move |info: &PanicHookInfo| {
        if let Some(at) = info.location() {
            *sink.lock().unwrap() = Some((at.file().to_string(), at.line()));
        }
    }));
    let expected_line = line!() + 1;
    let caught = panic::catch_unwind(|| assert_eq!(1 + 1, 3, "fails on purpose"));
    let _ = panic::take_hook();

    assert!(caught.is_err());
    let (file, line) = seen
        .lock()
        .unwrap()
        .clone()
        .expect("the panic has a location");
    assert!(
        file.ends_with("build_memory.rs"),
        "file of the panic: {file}"
    );
    assert_eq!(line, expected_line, "line of the panic");
}

#[inline(never)]
fn capture_here() -> String {
    Backtrace::force_capture().to_string()
}

#[test]
fn a_backtrace_through_our_code_keeps_file_and_line() {
    let trace = capture_here();
    let ours = trace.lines().any(|l| {
        l.contains("build_memory.rs:")
            && l.split("build_memory.rs:")
                .nth(1)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    });
    assert!(
        ours,
        "a frame in this file carries build_memory.rs:<line>; trace was:\n{trace}"
    );
}
