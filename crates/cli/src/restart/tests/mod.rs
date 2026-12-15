//! How `hulahoop update` finds the `up` that started a server, and the pid
//! file `up` keeps.

use crate::restart::{parent_in_stat, up_of, PidFile};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::{fs, process};
use tempfile::TempDir;

/// A `sh` that starts a `sleep` and waits for it: the `sh` is the parent.
fn parent_and_child() -> (Child, u32) {
    let mut parent = Command::new("sh")
        .args(["-c", "sleep 60 & echo $!; wait"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start sh");
    let mut line = String::new();
    let stdout = parent.stdout.take().unwrap();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    (parent, line.trim().parse().expect("the sleep's pid"))
}

fn stop(mut child: Child, grandchild: u32) {
    let _ = Command::new("kill").arg(grandchild.to_string()).status();
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn up_of_names_the_live_parent_of_the_server() {
    let dir = TempDir::new().unwrap();
    let (parent, server) = parent_and_child();
    fs::write(dir.path().join("up.pid"), parent.id().to_string()).unwrap();

    let found = up_of(dir.path(), i64::from(server));

    let expected = parent.id();
    stop(parent, server);
    assert_eq!(found, Some(expected));
}

#[test]
fn up_of_is_none_without_a_file_or_with_text_that_is_no_pid() {
    let dir = TempDir::new().unwrap();
    let (parent, server) = parent_and_child();

    let missing = up_of(dir.path(), i64::from(server));
    fs::write(dir.path().join("up.pid"), "not a pid").unwrap();
    let unreadable = up_of(dir.path(), i64::from(server));

    stop(parent, server);
    assert_eq!(missing, None);
    assert_eq!(unreadable, None);
}

#[test]
fn up_of_is_none_for_a_dead_process() {
    let dir = TempDir::new().unwrap();
    let mut gone = Command::new("true").spawn().unwrap();
    let pid = gone.id();
    gone.wait().unwrap();
    fs::write(dir.path().join("up.pid"), pid.to_string()).unwrap();

    assert_eq!(up_of(dir.path(), i64::from(process::id())), None);
}

#[test]
fn up_of_is_none_for_a_live_process_that_is_not_the_servers_parent() {
    let dir = TempDir::new().unwrap();
    let (parent, server) = parent_and_child();
    let mut bystander = Command::new("sleep").arg("60").spawn().unwrap();
    fs::write(dir.path().join("up.pid"), bystander.id().to_string()).unwrap();

    let found = up_of(dir.path(), i64::from(server));

    let _ = bystander.kill();
    let _ = bystander.wait();
    stop(parent, server);
    assert_eq!(found, None);
}

#[test]
fn the_pid_file_holds_this_process_and_is_removed_when_dropped() {
    let dir = TempDir::new().unwrap();
    let file = PidFile::write(dir.path()).unwrap();
    let path = dir.path().join("up.pid");

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        process::id().to_string()
    );
    drop(file);
    assert!(!path.exists());
}

#[test]
fn the_parent_is_read_after_a_command_name_with_spaces_and_parentheses() {
    let stat = "4242 (a (strange) name) S 17 4242 4242 0 -1";

    assert_eq!(parent_in_stat(stat), Some(17));
    assert_eq!(parent_in_stat("garbage"), None);
}
