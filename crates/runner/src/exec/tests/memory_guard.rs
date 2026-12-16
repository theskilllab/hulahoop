//! What a run the memory guard stopped says, and what the guard logs.

use super::*;
use crate::shares::MemoryGuard;
use hulahoop_core::StopKind;
use std::io;
use std::sync::Mutex as StdMutex;
use tracing::subscriber;

/// A writer the log lines of one test go to.
#[derive(Clone, Default)]
struct Captured(Arc<StdMutex<Vec<u8>>>);

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn logged(step: MemoryGuard, stalled: Option<f64>) -> String {
    let captured = Captured::default();
    let writer = captured.clone();
    let collector = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    subscriber::with_default(collector, || {
        log_memory_step(step, "run-7", 498, stalled);
    });
    let text = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    text
}

/// Done when 6: every pause and stop line carries the stall figure beside
/// `free_mb`, and an unknown one says so.
#[test]
fn every_pause_and_stop_line_carries_the_stall_figure() {
    for step in [
        MemoryGuard::Pause(0),
        MemoryGuard::Resume(0),
        MemoryGuard::Stop(0),
        MemoryGuard::StopLone(0),
    ] {
        let line = logged(step, Some(31.0));
        assert!(line.contains("run-7"), "{step:?}: {line}");
        assert!(line.contains("free_mb=498"), "{step:?}: {line}");
        assert!(line.contains("stalled=Some(31.0)"), "{step:?}: {line}");
        let unknown = logged(step, None);
        assert!(unknown.contains("stalled=None"), "{step:?}: {unknown}");
    }
    assert!(logged(MemoryGuard::Stop(0), None).contains("which is queued again"));
    assert!(logged(MemoryGuard::StopLone(0), None).contains("which goes to a person"));
}

/// The two stop messages say what became of the run and what the host had.
/// Their wording is for people: the server decides from the kind.
#[test]
fn the_two_stop_messages_say_what_became_of_the_run() {
    let queued = memory_stop_queued(498, Some(31.4));
    assert!(queued.contains("queued again"), "{queued}");
    assert!(queued.contains("498 MB available"), "{queued}");
    assert!(queued.contains("stalled 31% of the time"), "{queued}");
    assert!(!queued.contains('\n'), "{queued}");

    let lone = memory_stop_lone(498, 15934, Some(31.4), 8120, Some(("rustc", 5210)));
    assert!(lone.contains("not started again by itself"), "{lone}");
    assert!(lone.contains("498 MB available of 15934 MB"), "{lone}");
    assert!(lone.contains("stalled 31% of the time"), "{lone}");
    assert!(
        lone.contains("the run held 8120 MB, 5210 MB of it in rustc"),
        "{lone}"
    );
    assert!(!lone.contains('\n'), "{lone}");

    let unknown = memory_stop_lone(498, 15934, None, 8120, None);
    assert!(unknown.contains("stall figure unknown"), "{unknown}");
    assert!(unknown.contains("the run held 8120 MB."), "{unknown}");
    assert!(!unknown.contains("of it in"), "{unknown}");
    assert!(memory_stop_queued(498, None).contains("stall figure unknown"));
}

/// A light run over its allowance is told, in one line, what it held and
/// that it is started again and told to ask for build room first.
#[test]
fn the_over_allowance_message_says_what_the_run_held_and_what_comes_next() {
    let message = over_allowance_message(1024, 1830, Some(("rustc", 1210)));
    assert_eq!(
        message,
        "this run was stopped because it used more than the 1024 MB a turn starts with, without asking for build room: it held 1830 MB, 1210 MB of it in rustc. It is started again by itself and told to ask first."
    );
    let bare = over_allowance_message(1024, 1830, None);
    assert_eq!(
        bare,
        "this run was stopped because it used more than the 1024 MB a turn starts with, without asking for build room: it held 1830 MB. It is started again by itself and told to ask first."
    );
    assert!(!message.contains('\n'));
}

/// The run carries the kind and the message it was stopped with, for its
/// turn to report.
#[test]
fn a_run_stopped_for_memory_keeps_its_kind_and_message() {
    let watch = RunWatch::new(Meter::new(Need::DEFAULT));
    assert!(!watch.is_out_of_memory());
    assert!(watch.memory_stop().is_none());
    watch.stop_for_memory(StopKind::MemoryQueued, memory_stop_queued(498, Some(31.0)));
    assert!(watch.is_out_of_memory());
    assert!(matches!(
        watch.memory_stop(),
        Some((StopKind::MemoryQueued, message)) if message.contains("queued again")
    ));

    let lone = RunWatch::new(Meter::new(Need::DEFAULT));
    lone.stop_for_memory(
        StopKind::MemoryLone,
        memory_stop_lone(498, 15934, None, 8120, None),
    );
    assert!(matches!(
        lone.memory_stop(),
        Some((StopKind::MemoryLone, _))
    ));
}
