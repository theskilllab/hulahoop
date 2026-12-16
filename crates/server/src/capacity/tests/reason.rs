//! One test per row of the wording table: the short sentence a queued run
//! shows, and the breakdown its tooltip carries.

use crate::capacity::reason::{Cores, Reason};
use crate::capacity::ShortOf;

const GB: u64 = 1_000_000_000;

fn memory(needs: u64, left: u64, reported: Option<(u64, u64)>) -> Reason {
    Reason::Memory {
        needs,
        left,
        reserve: reported.map(|(reserve, _)| reserve),
        host_free: reported.map(|(_, free)| free),
        cores: None,
    }
}

fn disk(needs: u64, left: u64, reported: Option<(u64, u64)>) -> Reason {
    Reason::Disk {
        needs,
        left,
        reserve: reported.map(|(reserve, _)| reserve),
        host_free: reported.map(|(_, free)| free),
    }
}

#[test]
fn not_enough_memory_names_the_amount_missing() {
    let reason = memory(
        4_500_000_000,
        1_400_000_000,
        Some((2_500_000_000, 6_700_000_000)),
    );
    assert_eq!(reason.sentence(), "Needs 3.1 GB more memory to start");
    assert_eq!(
        reason.detail().as_deref(),
        Some("Needs about 4.5 GB. 1.4 GB is left after the 2.5 GB reserve and running builds; the host has 6.7 GB free.")
    );
}

#[test]
fn memory_from_a_runner_that_reports_no_reserve_has_the_short_detail() {
    let reason = memory(4_500_000_000, 1_400_000_000, None);
    assert_eq!(reason.sentence(), "Needs 3.1 GB more memory to start");
    assert_eq!(
        reason.detail().as_deref(),
        Some("Needs about 4.5 GB; 1.4 GB is left for it.")
    );
}

/// The "room for 2 of its 8 cores" case is a wait for memory: the same
/// sentence, the cores in the tooltip.
#[test]
fn a_run_too_narrow_to_start_waits_for_memory_with_its_cores_in_the_detail() {
    let reason = Reason::Memory {
        needs: 4_400_000_000,
        left: 3_200_000_000,
        reserve: None,
        host_free: None,
        cores: Some(Cores {
            start: 4,
            share: 8,
            room: 2,
        }),
    };
    assert_eq!(reason.sentence(), "Needs 1.2 GB more memory to start");
    assert_eq!(
        reason.detail().as_deref(),
        Some("Needs about 4.4 GB; 3.2 GB is left for it. It starts on 4 of its 8 cores; there is room for 2.")
    );
}

#[test]
fn not_enough_disk_names_the_amount_missing() {
    let reason = disk(12 * GB, 4 * GB, Some((5 * GB, 9 * GB)));
    assert_eq!(reason.sentence(), "Needs 8.0 GB more disk space to start");
    assert_eq!(
        reason.detail().as_deref(),
        Some("Needs about 12.0 GB. 4.0 GB is left after the 5.0 GB reserve and running builds; the disk has 9.0 GB free.")
    );
    let unreported = disk(12 * GB, 4 * GB, None);
    assert_eq!(
        unreported.sentence(),
        "Needs 8.0 GB more disk space to start"
    );
    assert_eq!(
        unreported.detail().as_deref(),
        Some("Needs about 12.0 GB; 4.0 GB is left for it.")
    );
}

#[test]
fn not_enough_cpu_names_the_cores_missing() {
    let reason = Reason::Cpu {
        needs: 2.0,
        free: 0.5,
    };
    assert_eq!(reason.sentence(), "Needs 1.5 more CPU cores to start");
    assert_eq!(
        reason.detail().as_deref(),
        Some("Needs about 2.0 cores; 0.5 are free.")
    );
}

#[test]
fn the_reasons_without_figures_have_a_sentence_and_no_detail() {
    let rows = [
        (Reason::EveryCore, "Every CPU core is in use"),
        (
            Reason::Slots { running: 8, max: 8 },
            "All 8 run slots are in use",
        ),
        (Reason::Pressure, "The host is low on memory"),
        (
            Reason::OtherRun,
            "Waiting for this task's other run to finish",
        ),
        (
            Reason::Behind {
                key: "HUL-184".to_string(),
            },
            "Behind HUL-184 in the queue",
        ),
        (
            Reason::KeptFor {
                key: "HUL-184".to_string(),
            },
            "The room left is kept for HUL-184",
        ),
    ];
    for (reason, sentence) in rows {
        assert_eq!(reason.sentence(), sentence);
        assert_eq!(reason.detail(), None, "{sentence}");
    }
}

/// The slot sentence counts the runner's cap, not how many are going.
#[test]
fn the_slot_sentence_names_the_cap() {
    assert_eq!(
        Reason::Slots { running: 9, max: 8 }.sentence(),
        "All 8 run slots are in use"
    );
}

#[test]
fn the_first_in_the_queue_is_said_without_a_position() {
    let wait = memory(4_500_000_000, 1_400_000_000, None).said(1);
    assert_eq!(wait.reason, "Needs 3.1 GB more memory to start");
    assert_eq!(
        wait.detail.as_deref(),
        Some("Needs about 4.5 GB; 1.4 GB is left for it.")
    );
}

#[test]
fn a_run_further_back_is_told_its_place_on_the_sentence_only() {
    let behind = Reason::Behind {
        key: "HUL-184".to_string(),
    };
    for (position, said) in [
        (2, "2nd"),
        (3, "3rd"),
        (4, "4th"),
        (11, "11th"),
        (12, "12th"),
        (13, "13th"),
        (21, "21st"),
        (22, "22nd"),
        (23, "23rd"),
    ] {
        assert_eq!(
            behind.said(position).reason,
            format!("Behind HUL-184 in the queue · {said} in the queue")
        );
    }
    let wait = disk(12 * GB, 4 * GB, None).said(3);
    assert_eq!(
        wait.reason,
        "Needs 8.0 GB more disk space to start · 3rd in the queue"
    );
    assert_eq!(
        wait.detail.as_deref(),
        Some("Needs about 12.0 GB; 4.0 GB is left for it.")
    );
}

/// The Tasks bar reads its figure from the same reason as the sentence.
#[test]
fn a_room_reason_is_short_by_need_less_what_is_left() {
    assert_eq!(
        memory(4_500_000_000, 1_400_000_000, None).short(),
        Some((ShortOf::Memory, 3_100_000_000))
    );
    assert_eq!(
        disk(12 * GB, 4 * GB, None).short(),
        Some((ShortOf::Disk, 8 * GB))
    );
    assert_eq!(Reason::Pressure.short(), None);
    assert_eq!(
        Reason::Cpu {
            needs: 2.0,
            free: 0.5
        }
        .short(),
        None
    );
}

/// A run measured by cores is short of what starts it on half its share,
/// which is more than its need on one core.
#[test]
fn needing_raises_a_memory_reason_and_leaves_the_others() {
    let raised = memory(3 * GB, GB, None).needing(4 * GB);
    assert_eq!(raised.sentence(), "Needs 3.0 GB more memory to start");
    assert_eq!(raised.short(), Some((ShortOf::Memory, 3 * GB)));
    assert_eq!(
        Reason::Pressure.needing(4 * GB).sentence(),
        "The host is low on memory"
    );
    assert_eq!(
        disk(12 * GB, 4 * GB, None).needing(40 * GB).sentence(),
        "Needs 8.0 GB more disk space to start"
    );
}

/// A light run waiting for build room says what it lacks to build, with the
/// tooltip and the Tasks bar figure of a wait for memory.
#[test]
fn a_wait_for_build_room_says_build_with_the_memory_detail() {
    let reason = Reason::BuildRoom {
        needs: 4_500_000_000,
        left: 1_400_000_000,
        reserve: Some(2_500_000_000),
        host_free: Some(6_700_000_000),
        cores: None,
    };
    assert_eq!(reason.sentence(), "Needs 3.1 GB more memory to build");
    assert_eq!(
        reason.detail(),
        memory(
            4_500_000_000,
            1_400_000_000,
            Some((2_500_000_000, 6_700_000_000))
        )
        .detail()
    );
    assert_eq!(reason.short(), Some((ShortOf::Memory, 3_100_000_000)));
}
