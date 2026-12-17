use super::*;
use crate::resources::Rank;
use std::env;
use std::fs;
use std::fs::File;
use std::time::{Duration, SystemTime};

fn checkout(data: &Path, task: &str, age_secs: u64) -> PathBuf {
    let root = data.join("checkouts/project").join(task);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("target/debug")).unwrap();
    fs::write(root.join(".gitignore"), "/target/\n").unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join("target/debug/app"), "x".repeat(8192)).unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(init.status.success());
    idle_for(&root, age_secs);
    root
}

/// Makes a checkout look last worked in `age_secs` ago.
fn idle_for(root: &Path, age_secs: u64) {
    let at = SystemTime::now() - Duration::from_secs(age_secs);
    for entry in fs::read_dir(root).unwrap().flatten() {
        let _ = File::open(entry.path()).and_then(|file| file.set_modified(at));
    }
    File::open(root).unwrap().set_modified(at).unwrap();
}

fn data_dir(name: &str) -> PathBuf {
    let root = env::temp_dir().join(format!("hh-idle-{name}-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    fs::canonicalize(&root).unwrap()
}

#[test]
fn idle_checkouts_give_up_their_build_outputs_and_keep_their_work() {
    let data = data_dir("give");
    let old = checkout(&data, "old", 7200);
    let older = checkout(&data, "older", 9000);
    fs::write(old.join("src/wip.rs"), "// not committed\n").unwrap();
    idle_for(&old, 7200);

    let reclaimed = reclaim_idle(&data, u64::MAX, RECLAIM_IDLE_FOR);

    assert_eq!(reclaimed.len(), 2);
    // Longest idle first.
    assert_eq!(reclaimed[0].checkout, older);
    for root in [&old, &older] {
        assert!(!root.join("target").exists());
        assert!(root.join("src/main.rs").exists());
    }
    assert!(old.join("src/wip.rs").exists());
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn reclaiming_stops_once_enough_is_free() {
    let data = data_dir("enough");
    let old = checkout(&data, "old", 7200);
    let older = checkout(&data, "older", 9000);

    let reclaimed = reclaim_idle(&data, 1, RECLAIM_IDLE_FOR);

    assert_eq!(reclaimed.len(), 1);
    assert!(!older.join("target").exists());
    assert!(old.join("target").exists(), "the second was not needed");
    let _ = fs::remove_dir_all(&data);
}

const GIB: u64 = 1 << 30;

#[test]
fn the_disk_guard_does_nothing_while_the_reserve_is_intact() {
    assert_eq!(
        disk_guard(12 * GIB, 10 * GIB, &[GIB, 2 * GIB], false, false),
        DiskGuard::Fine
    );
    assert_eq!(
        disk_guard(10 * GIB, 10 * GIB, &[], false, true),
        DiskGuard::Fine
    );
}

#[test]
fn inside_the_reserve_it_reclaims_before_it_stops_anything() {
    // Low, not yet critical.
    assert_eq!(
        disk_guard(7 * GIB, 10 * GIB, &[GIB, 6 * GIB], false, true),
        DiskGuard::Reclaim
    );
    // Critical, but reclaiming has not been tried yet.
    assert_eq!(
        disk_guard(2 * GIB, 10 * GIB, &[GIB, 6 * GIB], false, false),
        DiskGuard::Reclaim
    );
    // A reclaim is running: wait for what it frees.
    assert_eq!(
        disk_guard(GIB, 10 * GIB, &[GIB, 6 * GIB], true, true),
        DiskGuard::Wait
    );
}

#[test]
fn critically_low_after_a_reclaim_it_stops_the_run_that_grew_most() {
    assert_eq!(
        disk_guard(2 * GIB, 10 * GIB, &[GIB, 6 * GIB, 3 * GIB], false, true),
        DiskGuard::Stop(1)
    );
    // A run already asked to stop reads as zero and is not picked again;
    // with nothing left to stop, reclaiming is all there is.
    assert_eq!(
        disk_guard(2 * GIB, 10 * GIB, &[0, 0], false, true),
        DiskGuard::Reclaim
    );
}

#[test]
fn a_run_asked_to_stop_for_disk_is_not_one_the_server_stopped() {
    let watch = RunWatch::new(Meter::new(Need {
        memory_bytes: GIB,
        disk_bytes: GIB,
        cpu_cores: 1.0,
        max_cores: None,
        rank: Rank::UNRANKED,
        light: false,
    }));
    assert!(!watch.is_out_of_disk());
    watch.stop_for_disk();
    assert!(watch.is_out_of_disk());
    // It still has to report: only a run the server stopped stays silent.
    assert!(!watch.is_stopped());
    assert!(DISK_NEARLY_FULL.starts_with("the disk is nearly full"));
}

#[tokio::test]
async fn a_checkout_in_use_or_just_worked_in_is_left_alone() {
    let data = data_dir("busy");
    let running = checkout(&data, "running", 7200);
    let recent = checkout(&data, "recent", 30);
    // A run holds its checkout for as long as it works in it.
    let lock = checkout_lock(&running);
    let _held = lock.lock().await;

    let reclaimed = reclaim_idle(&data, u64::MAX, RECLAIM_IDLE_FOR);

    assert_eq!(reclaimed, Vec::new());
    assert!(running.join("target/debug/app").exists());
    assert!(recent.join("target/debug/app").exists());
    let _ = fs::remove_dir_all(&data);
}
