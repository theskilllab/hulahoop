use super::*;
use crate::capacity::reason::Reason;
use crate::db;
use crate::db::Db;
use crate::engine::RunCompletion;
use crate::services::IssueService;
use chrono::Duration;
use std::path::PathBuf;
use std::time::Duration as StdDuration;
use std::{env, fs};
use tokio::time;

mod family;
mod four_tasks;
mod held;
mod light;
mod line;
mod reason;

/// The sentence a refused admission says, or none when the run may start.
fn refusal(admitted: Result<(), Reason>) -> Option<String> {
    admitted.err().map(|reason| reason.sentence())
}

#[test]
fn the_90th_percentile_is_the_nearest_rank() {
    let ten: Vec<u64> = (1..=10).collect();
    assert_eq!(percentile(&ten, 90.0), Some(9));
    assert_eq!(percentile(&[5u64, 1, 3], 90.0), Some(5));
    assert_eq!(percentile(&[2.5f64], 90.0), Some(2.5));
    let twenty: Vec<u64> = (1..=20).rev().collect();
    assert_eq!(percentile(&twenty, 90.0), Some(18));
    assert_eq!(percentile::<u64>(&[], 90.0), None);
}

fn need(memory: u64, disk: u64, cpu: f64) -> Need {
    Need {
        memory_bytes: memory,
        disk_bytes: disk,
        cpu_cores: cpu,
        basis: "test",
        floor_bytes: 0,
        measured_cores: None,
        max_cores: None,
        rank: None,
    }
}

fn room(memory: u64, disk: u64, cpu: f64) -> Capacity {
    Capacity {
        memory_bytes: memory,
        disk_bytes: disk,
        cpu_cores: cpu,
        max_runs: Some(4),
        running: Some(0),
        pressure: false,
        idle_memory_bytes: None,
        idle_disk_bytes: None,
        share_cores: None,
        paused: None,
        host_memory_bytes: None,
        host_disk_bytes: None,
        memory_reserve_bytes: None,
        disk_reserve_bytes: None,
    }
}

/// Runs split the cores, so what a run needs depends on its share: what
/// lies above its largest process follows the cores, the rest does not.
#[test]
fn a_need_is_scaled_to_the_share_of_cores_the_run_would_get() {
    let gb = 1_000_000_000;
    let measured = Need {
        floor_bytes: gb,
        measured_cores: Some(8.0),
        ..need(5 * gb, gb, 1.0)
    };
    assert_eq!(measured.for_share(Some(8.0)).memory_bytes, 5 * gb);
    assert_eq!(measured.for_share(Some(4.0)).memory_bytes, 3 * gb);
    assert_eq!(measured.for_share(Some(2.0)).memory_bytes, 2 * gb);
    // Less than a core is still a core's worth, and never under the floor.
    assert_eq!(measured.for_share(Some(0.5)).memory_bytes, gb + 4 * gb / 8);
    // Measured with few cores, it needs more with many.
    let small = Need {
        measured_cores: Some(2.0),
        ..measured
    };
    assert_eq!(small.for_share(Some(4.0)).memory_bytes, 9 * gb);
    // Nothing to scale by: a runner that does not split, a history that
    // did not say, a floor above the peak.
    assert_eq!(measured.for_share(None).memory_bytes, 5 * gb);
    assert_eq!(
        need(5 * gb, gb, 1.0).for_share(Some(2.0)).memory_bytes,
        5 * gb
    );
    let odd = Need {
        floor_bytes: 9 * gb,
        ..measured
    };
    assert_eq!(odd.for_share(Some(2.0)).memory_bytes, 5 * gb);
}

/// A runner that splits its cores never keeps a run waiting for CPU while
/// one more run still leaves each a whole core.
#[test]
fn a_runner_that_splits_its_cores_admits_by_memory_and_disk() {
    let gb = 1_000_000_000;
    let splitting = Capacity {
        share_cores: Some(2.0),
        ..beside_one(3 * gb, 2 * gb, 0.0)
    };
    assert_eq!(admit(&need(2 * gb, gb, 3.0), &splitting, 1), Ok(()));
    assert_eq!(
        refusal(admit(&need(4 * gb, gb, 3.0), &splitting, 1)).as_deref(),
        Some("Needs 1.0 GB more memory to start")
    );
    let crowded = Capacity {
        share_cores: Some(0.8),
        ..splitting
    };
    assert_eq!(
        refusal(admit(&need(gb, gb, 1.0), &crowded, 4)).as_deref(),
        Some("Every CPU core is in use")
    );
}

/// A build that needs more memory than the host has at every core is
/// started on the cores it fits, not started to run the host out.
#[test]
fn a_run_that_does_not_fit_every_core_starts_on_fewer() {
    let gb = 1_000_000_000;
    // 10 GB on 8 cores, 2 GB of it in one process: 1 GB a core above it.
    let build = Need {
        floor_bytes: 2 * gb,
        measured_cores: Some(8.0),
        ..need(10 * gb, gb, 1.0)
    };
    let idle = Capacity {
        share_cores: Some(8.0),
        idle_memory_bytes: Some(7 * gb),
        ..room(7 * gb, 50 * gb, 8.0)
    };
    let (alone, wait) = fit(build, &idle, 0);
    assert_eq!(alone.max_cores, Some(5));
    assert_eq!(alone.memory_bytes, 7 * gb);
    assert_eq!(wait, None);
    assert_eq!(admit(&alone, &idle, 0), Ok(()));

    // Room for every core: no limit at all.
    let roomy = Capacity {
        idle_memory_bytes: Some(12 * gb),
        ..idle
    };
    let (wide, _) = fit(build, &roomy, 0);
    assert_eq!(wide.max_cores, None);
    assert_eq!(wide.memory_bytes, 10 * gb);

    // An idle runner takes the run even when one core is too many.
    let tiny = Capacity {
        idle_memory_bytes: Some(gb),
        ..idle
    };
    let (squeezed, wait) = fit(build, &tiny, 0);
    assert_eq!(squeezed.max_cores, Some(1));
    assert_eq!(wait, None);

    // Nothing says how its memory follows its cores: left as it is.
    let (plain, wait) = fit(need(10 * gb, gb, 1.0), &idle, 0);
    assert_eq!((plain.max_cores, plain.memory_bytes), (None, 10 * gb));
    assert_eq!(wait, None);
}

/// Beside another run, a run takes the cores the room left allows, and
/// waits when that is less than half its even share.
#[test]
fn beside_others_a_run_narrows_a_little_or_waits() {
    let gb = 1_000_000_000;
    let build = Need {
        floor_bytes: 2 * gb,
        measured_cores: Some(8.0),
        ..need(10 * gb, gb, 1.0)
    };
    let beside = |free: u64| Capacity {
        share_cores: Some(4.0),
        idle_memory_bytes: Some(12 * gb),
        running: Some(1),
        ..room(free, 50 * gb, 8.0)
    };
    // Its even share fits: it may widen to every core once alone.
    let (even, wait) = fit(build, &beside(6 * gb), 1);
    assert_eq!((even.max_cores, even.memory_bytes), (None, 6 * gb));
    assert_eq!(wait, None);
    // Three of its four cores fit: it starts, and stays at three.
    let (narrowed, wait) = fit(build, &beside(5 * gb), 1);
    assert_eq!(
        (narrowed.max_cores, narrowed.memory_bytes),
        (Some(3), 5 * gb)
    );
    assert_eq!(wait, None);
    assert_eq!(admit(&narrowed, &beside(5 * gb), 1), Ok(()));
    // One of four is too narrow to be worth starting beside the other.
    let (thin, wait) = fit(build, &beside(3 * gb), 1);
    assert_eq!(thin.max_cores, Some(1));
    // It waits for the memory that starts it on two cores, half its share.
    let wait = wait.unwrap();
    assert_eq!(wait.sentence(), "Needs 1.0 GB more memory to start");
    assert_eq!(
        wait.detail().as_deref(),
        Some("Needs about 4.0 GB; 3.0 GB is left for it. It starts on 2 of its 4 cores; there is room for 1.")
    );
    // Not even one fits: the usual wait for memory.
    let (none, wait) = fit(build, &beside(gb), 1);
    assert_eq!(wait, None);
    assert_eq!(
        refusal(admit(&none, &beside(gb), 1)).as_deref(),
        Some("Needs 2.0 GB more memory to start")
    );
    // A host that only has room for five cores alone: the even share of
    // four is under that, and the limit once alone is five.
    let small = Capacity {
        idle_memory_bytes: Some(7 * gb),
        ..beside(6 * gb)
    };
    assert_eq!(fit(build, &small, 1).0.max_cores, Some(5));
}

/// [`room`] on a runner that already has one run live.
fn beside_one(memory: u64, disk: u64, cpu: f64) -> Capacity {
    Capacity {
        running: Some(1),
        ..room(memory, disk, cpu)
    }
}

#[test]
fn a_run_that_fits_is_admitted_and_one_that_does_not_says_why() {
    let gb = 1_000_000_000;
    assert_eq!(
        admit(&need(2 * gb, gb, 1.0), &room(3 * gb, 2 * gb, 2.0), 1),
        Ok(())
    );
    assert_eq!(
        admit(
            &need(2_400_000_000, gb, 1.0),
            &room(1_100_000_000, 9 * gb, 4.0),
            1
        )
        .map_err(|reason| reason.sentence()),
        Err("Needs 1.3 GB more memory to start".to_string())
    );
    assert_eq!(
        refusal(admit(
            &need(gb, 4_300_000_000, 1.0),
            &room(9 * gb, 2 * gb, 4.0),
            1
        ))
        .as_deref(),
        Some("Needs 2.3 GB more disk space to start")
    );
    assert_eq!(
        refusal(admit(&need(gb, gb, 1.0), &room(9 * gb, 9 * gb, 0.4), 1)).as_deref(),
        Some("Needs 0.6 more CPU cores to start")
    );
    let full = Capacity {
        running: Some(4),
        ..room(9 * gb, 9 * gb, 8.0)
    };
    assert_eq!(
        refusal(admit(&need(gb, gb, 1.0), &full, 4)).as_deref(),
        Some("All 4 run slots are in use")
    );
}

/// An idle runner takes the run whatever its need, as the loop did before
/// runs shared the host: a host smaller than the defaults, a disk whose
/// reserve leaves nothing, or busy cores never stop the one run. Only a
/// host short of memory starts nothing.
#[test]
fn an_idle_runner_takes_a_run_unless_it_is_short_of_memory() {
    let gb = 1_000_000_000;
    // A 4 GB host: 3 GiB of defaults never fit in what is left after the
    // reserve, and the run starts anyway.
    assert_eq!(
        admit(&need(3 * GIB, 4 * GIB, 1.0), &room(2 * gb, 0, -1.0), 0),
        Ok(())
    );
    let pressed = Capacity {
        pressure: true,
        ..room(0, 9 * gb, 8.0)
    };
    assert_eq!(
        refusal(admit(&need(gb, gb, 1.0), &pressed, 0)).as_deref(),
        Some("The host is low on memory")
    );
    assert_eq!(
        refusal(admit(&need(gb, gb, 1.0), &pressed, 1)).as_deref(),
        Some("The host is low on memory")
    );
}

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

struct World {
    directory: PathBuf,
    engine: Engine,
    workspace: Uuid,
    project: Uuid,
    repo: Uuid,
    developer: Uuid,
    tester: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// A repository with two agents, both of which passed preflight on it.
async fn world(tag: &str) -> World {
    let directory = env::temp_dir().join(format!("hulahoop-capacity-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, tester) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::hours(2);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,'Keep',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?,'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (agent, name) in [(developer, "Developer"), (tester, "Tester")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(agent).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
        sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
                .bind(agent).bind(repo).bind(now).execute(&db.pool).await.unwrap();
    }
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    World {
        directory,
        engine,
        workspace,
        project,
        repo,
        developer,
        tester,
    }
}

/// A task in progress, on the world's repository or on none.
async fn task(world: &World, number: i64, on_repo: bool) -> Uuid {
    let issue = Uuid::now_v7();
    let now = Utc::now();
    let (project, repo) = if on_repo {
        (Some(world.project), Some(world.repo))
    } else {
        (None, None)
    };
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(world.workspace).bind(project).bind(repo)
            .bind(format!("KEP-{number}")).bind(number).bind(now).bind(now)
            .execute(&world.engine.db.pool).await.unwrap();
    issue
}

/// A finished run on `issue` that measured what it used.
async fn measured(
    world: &World,
    issue: Uuid,
    repo: Option<Uuid>,
    agent: Uuid,
    (memory, cpu, disk): (i64, f64, i64),
) {
    let at = Utc::now() - Duration::minutes(30);
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, finished_at, peak_memory_bytes, cpu_cores, disk_growth_bytes, resource_scope) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?,?,?,?,?,'tree')")
            .bind(Uuid::now_v7()).bind(issue).bind(repo).bind(agent)
            .bind(db::now_rfc3339()).bind(at).bind(memory).bind(cpu).bind(disk)
            .execute(&world.engine.db.pool).await.unwrap();
    // Distinct creation times keep "the first run of its task" well defined.
    time::sleep(StdDuration::from_millis(5)).await;
}

/// A measured run that also says its largest process and its cores.
async fn measured_on(world: &World, number: i64, memory: i64, process: i64, cores: f64) {
    let issue = task(world, number, true).await;
    measured(
        world,
        issue,
        Some(world.repo),
        world.developer,
        (memory, 1.0, 10),
    )
    .await;
    sqlx::query("update runs set peak_process_bytes = ?, cores_allowed = ? where issue_id = ?")
        .bind(process)
        .bind(cores)
        .bind(issue)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

/// Runs measured on different shares of the cores agree on what a core
/// adds; their peaks alone would not, and the widest would be scaled as
/// if it were measured on the typical share.
#[tokio::test]
async fn runs_measured_on_different_shares_predict_per_core() {
    let world = world("per-core").await;
    // 200 in one process and 100 a core, on 8, 4 and 4 cores.
    measured_on(&world, 20, 1000, 200, 8.0).await;
    measured_on(&world, 21, 600, 200, 4.0).await;
    measured_on(&world, 22, 600, 200, 4.0).await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(need.measured_cores, Some(4.0));
    assert_eq!(need.floor_bytes, 200);
    assert_eq!(need.memory_bytes, 600);
    assert_eq!(need.for_share(Some(8.0)).memory_bytes, 1000);
}

async fn queued(world: &World, issue: Uuid, agent: Uuid) -> Run {
    world
        .engine
        .start_run(issue, Some(agent), None)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_run_with_no_history_is_given_the_defaults() {
    let world = world("defaults").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(need.basis, "defaults");
    assert_eq!(need.memory_bytes, 3 * GIB);
    assert_eq!(need.disk_bytes, 4 * GIB);
    assert_eq!(need.cpu_cores, 1.0);

    let scratch = task(&world, 2, false).await;
    let run = queued(&world, scratch, world.developer).await;
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(
        need.disk_bytes,
        512 * MIB,
        "a repo-less run gets a scratch directory"
    );
}

#[tokio::test]
async fn a_prediction_reads_the_closest_history_with_enough_runs() {
    let world = world("tiers").await;
    // Two runs by the developer are too few; with the tester's three the
    // repository has five: the median of their memory, and the 90th
    // percentile of their disk and CPU, are the prediction.
    for (n, memory) in [(10, 100), (11, 200)] {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (memory, 0.5, 10),
        )
        .await;
    }
    for (n, memory) in [(12, 300), (13, 400), (14, 500)] {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.tester,
            (memory, 2.0, 20),
        )
        .await;
    }
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(need.basis, "repository");
    assert_eq!(need.memory_bytes, 300);
    assert_eq!(need.cpu_cores, 2.0);
    assert_eq!(need.disk_bytes, 20);

    // A third developer run makes the developer's own history enough.
    let issue = task(&world, 15, true).await;
    measured(
        &world,
        issue,
        Some(world.repo),
        world.developer,
        (150, 0.25, 5),
    )
    .await;
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(need.basis, "repository and agent");
    assert_eq!(need.memory_bytes, 150);
    assert_eq!(need.cpu_cores, 0.5);
}

#[tokio::test]
async fn memory_is_predicted_from_the_typical_run_not_the_heaviest() {
    let world = world("typical").await;
    // Most runs of an agent only read; a few build and take far more. The
    // room set aside is what the typical one took, so another run fits
    // beside it. Disk stays cautious: the heavy run's growth is the figure.
    for (n, memory, disk) in [
        (10, 100, 10),
        (11, 110, 10),
        (12, 120, 10),
        (13, 130, 10),
        (14, 900, 80),
    ] {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (memory, 0.5, disk),
        )
        .await;
    }
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(need.memory_bytes, 120);
    assert_eq!(need.disk_bytes, 80);
}

#[tokio::test]
async fn a_later_turn_predicts_only_what_later_turns_added() {
    let world = world("later-turn").await;
    for n in 10..13 {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (100, 1.0, 9_000),
        )
        .await;
    }
    // The task already ran once, so its checkout exists. No later turn in
    // the history yet: a gigabyte is assumed.
    let issue = task(&world, 1, true).await;
    measured(
        &world,
        issue,
        Some(world.repo),
        world.developer,
        (100, 1.0, 9_000),
    )
    .await;
    let run = queued(&world, issue, world.developer).await;
    assert_eq!(
        world.engine.predict_need(&run).await.unwrap().disk_bytes,
        GIB
    );

    for n in 10..13 {
        let issue = task(&world, n + 10, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (100, 1.0, 9_000),
        )
        .await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (100, 1.0, 70),
        )
        .await;
    }
    assert_eq!(
        world.engine.predict_need(&run).await.unwrap().disk_bytes,
        70
    );
}

#[tokio::test]
async fn two_runs_on_one_repository_both_start_when_there_is_room() {
    let world = world("same-repo").await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    let a = queued(&world, first, world.developer).await;
    let b = queued(&world, second, world.developer).await;
    assert_eq!(a.repo_id, b.repo_id);

    let plenty = room(64 * GIB, 500 * GIB, 16.0);
    let (claimed, need) = world
        .engine
        .claim_run("r1", Some(plenty))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, a.id);
    assert_eq!(need.basis, "defaults", "the need it was admitted on");
    let busy = Capacity {
        running: Some(1),
        ..plenty
    };
    let claimed = world.engine.claim_run("r1", Some(busy)).await.unwrap();
    assert_eq!(claimed.map(|(run, _)| run.id), Some(b.id));
    assert!(world.engine.runner_capacity().await.unwrap().is_some());
}

#[tokio::test]
async fn a_claim_without_capacity_takes_the_oldest_run_as_before() {
    let world = world("old-runner").await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    let a = queued(&world, first, world.developer).await;
    queued(&world, second, world.developer).await;
    let (claimed, need) = world.engine.claim_run("old", None).await.unwrap().unwrap();
    assert_eq!(claimed.id, a.id);
    assert_eq!(
        need.memory_bytes,
        3 * GIB,
        "an old runner still learns the need"
    );
    assert_eq!(claimed.status, "running");
    assert!(
        world.engine.runner_capacity().await.unwrap().is_none(),
        "an old runner reports nothing"
    );
}

#[tokio::test]
async fn a_run_that_does_not_fit_waits_with_its_reason_until_it_does() {
    let world = world("waits").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let tight = beside_one(1_100_000_000, 500 * GIB, 8.0);
    assert!(world
        .engine
        .claim_run("r1", Some(tight))
        .await
        .unwrap()
        .is_none());
    let waiting = RunService::new(&world.engine.db).get(run.id).await.unwrap();
    assert_eq!(
        waiting.wait_reason.as_deref(),
        Some("Needs 2.1 GB more memory to start")
    );
    assert_eq!(
        waiting.wait_detail.as_deref(),
        Some("Needs about 3.2 GB; 1.1 GB is left for it.")
    );
    // The Tasks page is told how much more room would start it.
    let report = world.engine.runner_capacity().await.unwrap().unwrap();
    assert_eq!(
        (report.short_bytes, report.short_of.as_deref()),
        (Some(3 * GIB as i64 - 1_100_000_000), Some("memory"))
    );
    assert_eq!(report.short_reason, waiting.wait_reason);

    let claimed = world
        .engine
        .claim_run("r1", Some(beside_one(8 * GIB, 500 * GIB, 8.0)))
        .await
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(claimed.id, run.id);
    assert_eq!(claimed.wait_reason, None, "a claimed run waits for nothing");
    assert_eq!(claimed.wait_detail, None, "nor keeps a breakdown");
    let report = world.engine.runner_capacity().await.unwrap().unwrap();
    assert_eq!(report.short_bytes, None, "nothing is left waiting for room");
}

/// What a waiting run is short of is the least that would start it: its
/// memory on half its even share of the cores, or the disk it lacks.
#[test]
fn a_waiting_run_is_short_by_what_would_start_it() {
    let gb = 1_000_000_000;
    // Two gigabytes whatever its cores, one more for each of them.
    let build = Need {
        floor_bytes: 2 * gb,
        measured_cores: Some(8.0),
        ..need(10 * gb, gb, 1.0)
    };
    let beside = |free: u64| Capacity {
        share_cores: Some(4.0),
        idle_memory_bytes: Some(12 * gb),
        running: Some(1),
        ..room(free, 50 * gb, 8.0)
    };
    // Its even share is four cores, so it starts on two: four gigabytes.
    assert_eq!(short_of(build, &beside(6 * gb), 1), None);
    assert_eq!(
        short_of(build, &beside(3 * gb), 1),
        Some((ShortOf::Memory, gb)),
        "room for one core is still too narrow to start on"
    );
    assert_eq!(
        short_of(build, &beside(gb), 1),
        Some((ShortOf::Memory, 3 * gb))
    );
    // Memory fits, the disk does not.
    let no_disk = Capacity {
        disk_bytes: gb / 4,
        ..beside(6 * gb)
    };
    assert_eq!(
        short_of(build, &no_disk, 1),
        Some((ShortOf::Disk, gb - gb / 4))
    );
    // Alone it starts whatever the room, and a full or pressed runner is
    // not short of room: more of it would start nothing.
    assert_eq!(short_of(build, &beside(gb), 0), None);
    let full = Capacity {
        max_runs: Some(1),
        ..beside(gb)
    };
    assert_eq!(short_of(build, &full, 1), None);
    let pressed = Capacity {
        pressure: true,
        ..beside(gb)
    };
    assert_eq!(short_of(build, &pressed, 1), None);
    // A run whose history does not say how memory follows cores is
    // short by its whole need.
    assert_eq!(
        short_of(need(10 * gb, gb, 1.0), &beside(gb), 1),
        Some((ShortOf::Memory, 9 * gb))
    );
}

/// A run measured by cores is short of the memory that starts it on half
/// its share, not of its need on one core: the sentence, the Tasks bar's
/// figure and its sentence name the same amount.
#[tokio::test]
async fn a_measured_run_says_the_amount_the_tasks_bar_shows() {
    let world = world("measured-short").await;
    // Two gigabytes in one process and one more for each of eight cores.
    for n in 20..23 {
        measured_on(&world, n, 10_000_000_000, 2_000_000_000, 8.0).await;
    }
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let beside = Capacity {
        share_cores: Some(4.0),
        idle_memory_bytes: Some(12_000_000_000),
        idle_disk_bytes: Some(500 * GIB),
        ..beside_one(1_000_000_000, 500 * GIB, 8.0)
    };
    assert_eq!(claimed_with(&world, beside).await, None);
    let waiting = RunService::new(&world.engine.db).get(run.id).await.unwrap();
    let report = world.engine.runner_capacity().await.unwrap().unwrap();
    let short = report.short_bytes.expect("the run is short of memory") as u64;
    assert_eq!(report.short_of.as_deref(), Some("memory"));
    assert_eq!(
        waiting.wait_reason.as_deref(),
        Some(format!("Needs {} more memory to start", gb(short)).as_str())
    );
    assert_eq!(report.short_reason, waiting.wait_reason);
    // Freeing its need on one core would not start it.
    let one_core = world
        .engine
        .predict_need(&run)
        .await
        .unwrap()
        .for_share(Some(1.0))
        .memory_bytes;
    assert!(short > one_core - 1_000_000_000, "{short} vs {one_core}");
}

/// The breakdown stays off the position: a run further back has its place
/// on the sentence and the same tooltip as the first.
#[tokio::test]
async fn a_second_waiting_run_keeps_its_breakdown_without_the_position() {
    let world = world("position-detail").await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    queued_ago(&world, first, 6).await;
    let b = queued_ago(&world, second, 5).await;
    assert_eq!(
        claimed_with(&world, beside_one(GIB, 500 * GIB, 8.0)).await,
        None
    );
    let next = RunService::new(&world.engine.db).get(b.id).await.unwrap();
    assert!(next
        .wait_reason
        .as_deref()
        .unwrap()
        .ends_with(" · 2nd in the queue"));
    let detail = next.wait_detail.expect("a wait for memory has a breakdown");
    assert!(detail.starts_with("Needs about "), "{detail}");
    assert!(!detail.contains("in the queue"), "{detail}");
}

#[tokio::test]
async fn a_run_that_waited_too_long_is_not_overtaken() {
    let world = world("fairness").await;
    // The repository's runs are big; repo-less runs of the developer are
    // small, so a newer repo-less run would fit where the older one does not.
    for n in 10..13 {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (6_000_000_000, 1.0, 1_000),
        )
        .await;
        let scratch = task(&world, n + 10, false).await;
        measured(
            &world,
            scratch,
            None,
            world.developer,
            (2_000_000_000, 0.1, 1_000),
        )
        .await;
    }
    let big = task(&world, 1, true).await;
    let small = task(&world, 2, false).await;
    let older = queued(&world, big, world.developer).await;
    let newer = queued(&world, small, world.developer).await;
    // Beside one live run there is room for the small run only; an idle
    // runner would have room for the big one too.
    let half = Capacity {
        idle_memory_bytes: Some(8 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..beside_one(3 * GIB, 500 * GIB, 8.0)
    };

    // A fresh wait lets the small run go first.
    let claimed = world.engine.claim_run("r1", Some(half)).await.unwrap();
    assert_eq!(claimed.map(|(run, _)| run.id), Some(newer.id));
    sqlx::query("update runs set status = 'queued', runner_id = null where id = ?")
        .bind(newer.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();

    // Ten minutes on, the big run holds the queue.
    let long_ago = Utc::now() - Duration::minutes(11);
    sqlx::query("update runs set created_at = ? where id = ?")
        .bind(long_ago)
        .bind(older.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    assert!(world
        .engine
        .claim_run("r1", Some(half))
        .await
        .unwrap()
        .is_none());
    let held = RunService::new(&world.engine.db)
        .get(newer.id)
        .await
        .unwrap();
    assert!(
        held.wait_reason
            .as_deref()
            .unwrap()
            .starts_with("Behind KEP-1 in the queue"),
        "the held run names the task it waits behind: {:?}",
        held.wait_reason
    );
    let older = RunService::new(&world.engine.db)
        .get(older.id)
        .await
        .unwrap();
    let reason = older.wait_reason.unwrap();
    assert!(
        reason.starts_with("Needs ") && reason.ends_with(" GB more memory to start"),
        "{reason}"
    );

    // A run bigger than an idle runner's room never fits beside another,
    // so it holds nothing back; it starts once the runner is idle.
    let small_host = Capacity {
        idle_memory_bytes: Some(5 * GIB),
        ..half
    };
    let claimed = world
        .engine
        .claim_run("r1", Some(small_host))
        .await
        .unwrap();
    assert_eq!(claimed.map(|(run, _)| run.id), Some(newer.id));
    let idle = Capacity {
        running: Some(0),
        ..small_host
    };
    let claimed = world.engine.claim_run("r2", Some(idle)).await.unwrap();
    assert_eq!(claimed.map(|(run, _)| run.id), Some(older.id));
}

/// An idle runner takes the oldest run even when its prediction is bigger
/// than the host's room, so a small host still works one run at a time;
/// a host short of memory takes nothing.
#[tokio::test]
async fn an_idle_runner_never_stalls_on_a_big_prediction() {
    let world = world("idle").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let pressed = Capacity {
        pressure: true,
        ..room(0, 0, 2.0)
    };
    assert!(world
        .engine
        .claim_run("r1", Some(pressed))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        RunService::new(&world.engine.db)
            .get(run.id)
            .await
            .unwrap()
            .wait_reason
            .as_deref(),
        Some("The host is low on memory")
    );
    let small = room(GIB, 0, 1.0);
    let (claimed, need) = world
        .engine
        .claim_run("r1", Some(small))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, run.id);
    assert!(need.memory_bytes > small.memory_bytes);
}

/// A runner with every slot taken claims nothing, and every queued run
/// says why in one write; its report still reaches the Tasks page.
#[tokio::test]
async fn a_full_runner_takes_nothing_and_says_so() {
    let world = world("full").await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    let a = queued(&world, first, world.developer).await;
    let b = queued(&world, second, world.developer).await;
    let full = Capacity {
        running: Some(4),
        ..room(64 * GIB, 500 * GIB, 16.0)
    };
    assert!(!world.engine.report_capacity(&full).await.unwrap());
    assert!(world
        .engine
        .claim_run("r1", Some(full))
        .await
        .unwrap()
        .is_none());
    for run in [a.id, b.id] {
        assert_eq!(
            RunService::new(&world.engine.db)
                .get(run)
                .await
                .unwrap()
                .wait_reason
                .as_deref(),
            Some("All 4 run slots are in use")
        );
    }
    let report = world.engine.runner_capacity().await.unwrap().unwrap();
    assert_eq!(report.max_runs, Some(4));
}

/// A history that cannot be read costs the run its prediction, not the
/// claim: the run is admitted on the defaults.
#[tokio::test]
async fn a_prediction_that_fails_falls_back_to_the_defaults() {
    let world = world("broken-history").await;
    for n in 10..13 {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (1, 1.0, 1),
        )
        .await;
    }
    // A row no prediction can read.
    sqlx::query("update runs set peak_memory_bytes = 'a lot' where repo_id = ?")
        .bind(world.repo)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    assert!(world.engine.predict_need(&run).await.is_err());
    let (claimed, need) = world
        .engine
        .claim_run("r1", Some(beside_one(64 * GIB, 500 * GIB, 16.0)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, run.id);
    assert_eq!(need.basis, "defaults");
    assert_eq!(need.memory_bytes, 3 * GIB);
}

/// A task whose checkout was cleaned up since its last run (it moved to
/// another repository) makes a fresh one, so its next run is predicted
/// the whole checkout.
#[tokio::test]
async fn a_cleaned_up_checkout_is_predicted_in_full() {
    let world = world("cleaned").await;
    let issue = task(&world, 1, true).await;
    measured(
        &world,
        issue,
        Some(world.repo),
        world.developer,
        (1, 1.0, 1),
    )
    .await;
    let run = queued(&world, issue, world.developer).await;
    assert_eq!(
        world.engine.predict_need(&run).await.unwrap().disk_bytes,
        GIB
    );
    sqlx::query("insert into runner_jobs (id, repo_id, issue_id, kind, payload, status, created_at) values (?,?,?,'cleanup','{}','succeeded',?)")
            .bind(Uuid::now_v7()).bind(world.repo).bind(issue).bind(db::now_rfc3339())
            .execute(&world.engine.db.pool).await.unwrap();
    assert_eq!(
        world.engine.predict_need(&run).await.unwrap().disk_bytes,
        4 * GIB
    );
}

/// A start the server refuses spends no turn: the task keeps every turn
/// its workflow allows for the run that does start.
#[tokio::test]
async fn a_refused_start_does_not_spend_a_turn() {
    let world = world("refused").await;
    let issue = task(&world, 1, true).await;
    sqlx::query("delete from agent_preflight")
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    let task_row = IssueService::new(&world.engine.db)
        .get(issue)
        .await
        .unwrap();
    assert!(world
        .engine
        .dispatch_if_agent_owns(&task_row)
        .await
        .is_err());
    let after = IssueService::new(&world.engine.db)
        .get(issue)
        .await
        .unwrap();
    assert_eq!(after.turns_used, 0);

    sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
            .bind(world.developer).bind(world.repo).bind(Utc::now())
            .execute(&world.engine.db.pool).await.unwrap();
    world.engine.dispatch_if_agent_owns(&after).await.unwrap();
    assert_eq!(
        IssueService::new(&world.engine.db)
            .get(issue)
            .await
            .unwrap()
            .turns_used,
        1
    );
    // The turn was spent with the run, so a run that fails at once gets
    // it back however soon it fails.
    world.engine.refund_turn(issue, world.developer).await;
    assert_eq!(
        IssueService::new(&world.engine.db)
            .get(issue)
            .await
            .unwrap()
            .turns_used,
        0
    );
}

/// The heartbeat's reply says what the server thinks of the run, so a
/// runner stops a run that was cancelled; an exited agent's group is
/// forgotten, so a cancel never signals a number reused since.
#[tokio::test]
async fn a_heartbeat_answers_with_the_run_status() {
    let world = world("heartbeat").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    world.engine.claim_run("r1", None).await.unwrap().unwrap();
    let beat = world
        .engine
        .heartbeat(run.id, Some(4_242_424), Some(4_242_424))
        .await
        .unwrap();
    assert_eq!(beat.as_deref(), Some("running"));
    assert_eq!(
        RunService::new(&world.engine.db)
            .get(run.id)
            .await
            .unwrap()
            .pgid,
        Some(4_242_424)
    );
    world.engine.heartbeat(run.id, None, None).await.unwrap();
    assert_eq!(
        RunService::new(&world.engine.db)
            .get(run.id)
            .await
            .unwrap()
            .pgid,
        Some(4_242_424)
    );
    world
        .engine
        .heartbeat(run.id, Some(0), Some(0))
        .await
        .unwrap();
    let cleared = RunService::new(&world.engine.db).get(run.id).await.unwrap();
    assert_eq!((cleared.pid, cleared.pgid), (None, None));
    world.engine.cancel_run(run.id).await.unwrap();
    let beat = world.engine.heartbeat(run.id, None, None).await.unwrap();
    assert_eq!(beat.as_deref(), Some("cancelled"));
    assert_eq!(
        world
            .engine
            .heartbeat(Uuid::now_v7(), None, None)
            .await
            .unwrap(),
        None
    );
}

/// Runs measured over the agent's own process group missed the builds
/// the agent started, so they say nothing of what the next run needs.
#[tokio::test]
async fn runs_measured_over_the_agents_group_alone_predict_nothing() {
    let world = world("scope").await;
    let issue = task(&world, 1, true).await;
    for _ in 0..4 {
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (130_000_000, 1.0, 0),
        )
        .await;
    }
    sqlx::query("update runs set resource_scope = null")
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    let run = queued(&world, issue, world.developer).await;
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(need.basis, "defaults");
    assert_eq!(need.memory_bytes, DEFAULT_MEMORY);

    sqlx::query("update runs set resource_scope = 'tree' where finished_at is not null")
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(need.basis, "repository and agent");
    assert_eq!(need.memory_bytes, 130_000_000);
}

/// The scope a runner names is kept only when it is the one known here.
#[tokio::test]
async fn a_completion_says_what_its_measures_cover() {
    let world = world("scoped").await;
    let issue = task(&world, 1, true).await;
    let scope_of = |scope: serde_json::Value| {
        let world = &world;
        async move {
            let run = queued(world, issue, world.developer).await;
            let mut body = serde_json::json!({
                "status": "failed", "error": "boom",
                "peakMemoryBytes": 5, "cpuCores": 1.0, "diskGrowthBytes": 1,
            });
            if !scope.is_null() {
                body["resourceScope"] = scope;
            }
            let completion: RunCompletion = serde_json::from_value(body).unwrap();
            world.engine.complete_run(run.id, completion).await.unwrap();
            let (scope,): (Option<String>,) =
                sqlx::query_as("select resource_scope from runs where id = ?")
                    .bind(run.id)
                    .fetch_one(&world.engine.db.pool)
                    .await
                    .unwrap();
            scope
        }
    };
    assert_eq!(
        scope_of(serde_json::json!("tree")).await.as_deref(),
        Some("tree")
    );
    assert_eq!(scope_of(serde_json::Value::Null).await, None);
    assert_eq!(scope_of(serde_json::json!("everything")).await, None);
}

#[tokio::test]
async fn a_finished_run_keeps_what_it_measured() {
    let world = world("measured").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let completion: RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "failed",
        "error": "boom",
        "peakMemoryBytes": 1_500_000_000i64,
        "cpuCores": 1.5,
        "diskGrowthBytes": -20,
    }))
    .unwrap();
    world.engine.complete_run(run.id, completion).await.unwrap();
    let run = RunService::new(&world.engine.db).get(run.id).await.unwrap();
    assert_eq!(run.peak_memory_bytes, Some(1_500_000_000));
    assert_eq!(run.cpu_cores, Some(1.5));
    assert_eq!(
        run.disk_growth_bytes,
        Some(0),
        "a shrinking checkout grew by nothing"
    );
}

// ---- Ranking: finish started work first ----

/// Sets what the ranking looks at on a task: its status, priority and
/// the target date of a milestone it belongs to.
async fn standing(world: &World, issue: Uuid, status: &str, priority: &str, due: Option<&str>) {
    let pool = &world.engine.db.pool;
    let milestone = match due {
        Some(date) => {
            let id = Uuid::now_v7();
            let now = Utc::now();
            sqlx::query("insert into milestones (id, workspace_id, title, target_date, created_at, updated_at) values (?,?,'M',?,?,?)")
                    .bind(id).bind(world.workspace).bind(date).bind(now).bind(now)
                    .execute(pool).await.unwrap();
            Some(id)
        }
        None => None,
    };
    sqlx::query("update issues set status = ?, priority = ?, milestone_id = ? where id = ?")
        .bind(status)
        .bind(priority)
        .bind(milestone)
        .bind(issue)
        .execute(pool)
        .await
        .unwrap();
}

async fn queued_ago(world: &World, issue: Uuid, minutes: i64) -> Run {
    let run = queued(world, issue, world.developer).await;
    sqlx::query("update runs set created_at = ? where id = ?")
        .bind(Utc::now() - Duration::minutes(minutes))
        .bind(run.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    run
}

/// Room beside one live run for exactly one default run.
fn one_slot() -> Capacity {
    beside_one(4 * GIB, 500 * GIB, 8.0)
}

async fn claimed_with(world: &World, capacity: Capacity) -> Option<Uuid> {
    world
        .engine
        .claim_run("r1", Some(capacity))
        .await
        .unwrap()
        .map(|(run, _)| run.id)
}

/// Done when 1.
#[tokio::test]
async fn the_run_of_a_task_in_review_starts_before_an_older_to_do_run() {
    let world = world("rank-status").await;
    let todo = task(&world, 1, true).await;
    let review = task(&world, 2, true).await;
    let in_progress = task(&world, 3, true).await;
    let a = queued_ago(&world, todo, 5).await;
    let b = queued_ago(&world, in_progress, 4).await;
    let c = queued_ago(&world, review, 3).await;
    standing(&world, todo, "todo", "urgent", Some("2026-01-01")).await;
    standing(&world, in_progress, "in_progress", "low", None).await;
    standing(&world, review, "in_review", "low", None).await;
    // Status outranks due date and priority.
    assert_eq!(claimed_with(&world, one_slot()).await, Some(c.id));
    sqlx::query("update runs set status = 'succeeded' where id = ?")
        .bind(c.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(claimed_with(&world, one_slot()).await, Some(b.id));
    sqlx::query("update runs set status = 'succeeded' where id = ?")
        .bind(b.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(claimed_with(&world, one_slot()).await, Some(a.id));
}

/// Done when 2: due date, then priority, then age.
#[tokio::test]
async fn within_a_status_due_date_then_priority_then_age_decide() {
    // Earlier milestone date first, even when queued later and less urgent;
    // a dated task before an undated one.
    let world = world("rank-due").await;
    let undated = task(&world, 1, true).await;
    let late = task(&world, 2, true).await;
    let early = task(&world, 3, true).await;
    queued_ago(&world, undated, 9).await;
    queued_ago(&world, late, 8).await;
    let expected = queued_ago(&world, early, 7).await;
    standing(&world, undated, "in_progress", "urgent", None).await;
    standing(&world, late, "in_progress", "urgent", Some("2026-09-01")).await;
    standing(&world, early, "in_progress", "low", Some("2026-03-01")).await;
    assert_eq!(claimed_with(&world, one_slot()).await, Some(expected.id));

    // No dates: the higher priority first.
    let world = self::world("rank-priority").await;
    let low = task(&world, 1, true).await;
    let high = task(&world, 2, true).await;
    let medium = task(&world, 3, true).await;
    queued_ago(&world, low, 9).await;
    queued_ago(&world, medium, 8).await;
    let expected = queued_ago(&world, high, 7).await;
    standing(&world, low, "in_progress", "low", None).await;
    standing(&world, medium, "in_progress", "medium", None).await;
    standing(&world, high, "in_progress", "high", None).await;
    assert_eq!(claimed_with(&world, one_slot()).await, Some(expected.id));

    // Otherwise the older run.
    let world = self::world("rank-age").await;
    let newer = task(&world, 1, true).await;
    let older = task(&world, 2, true).await;
    queued_ago(&world, newer, 3).await;
    let expected = queued_ago(&world, older, 6).await;
    standing(&world, newer, "in_progress", "medium", Some("2026-03-01")).await;
    standing(&world, older, "in_progress", "medium", Some("2026-03-01")).await;
    assert_eq!(claimed_with(&world, one_slot()).await, Some(expected.id));
}

/// A world where the repository's runs are big and repo-less runs small:
/// beside one live run only a small run fits.
async fn big_and_small(world: &World) -> Capacity {
    for n in 10..13 {
        let issue = task(world, n, true).await;
        measured(
            world,
            issue,
            Some(world.repo),
            world.developer,
            (6_000_000_000, 1.0, 1_000),
        )
        .await;
        let scratch = task(world, n + 10, false).await;
        measured(
            world,
            scratch,
            None,
            world.developer,
            (2_000_000_000, 0.1, 1_000),
        )
        .await;
    }
    Capacity {
        idle_memory_bytes: Some(8 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..beside_one(3 * GIB, 500 * GIB, 8.0)
    }
}

/// Done when 3.
#[tokio::test]
async fn a_to_do_run_is_held_while_started_work_waits() {
    let world = world("hold").await;
    let half = big_and_small(&world).await;
    let big = task(&world, 1, true).await;
    let small = task(&world, 2, false).await;
    let started = queued_ago(&world, big, 1).await;
    let fresh = queued_ago(&world, small, 0).await;
    standing(&world, big, "in_progress", "medium", None).await;
    standing(&world, small, "todo", "medium", None).await;
    // The small run would fit, but the task that is further along waits.
    assert_eq!(claimed_with(&world, half).await, None);
    let held = RunService::new(&world.engine.db)
        .get(fresh.id)
        .await
        .unwrap();
    let reason = held.wait_reason.unwrap();
    assert!(
        reason.starts_with("KEP-1 goes first, as it is further along"),
        "{reason}"
    );
    let waiting = RunService::new(&world.engine.db)
        .get(started.id)
        .await
        .unwrap();
    let reason = waiting.wait_reason.unwrap();
    assert!(
        reason.starts_with("Needs ") && reason.contains(" GB more memory to start"),
        "{reason}"
    );

    // A To do run waiting behind a To do run is not held that way: the
    // small run takes the gap.
    standing(&world, big, "todo", "medium", None).await;
    assert_eq!(claimed_with(&world, half).await, Some(fresh.id));
}

/// Done when 4.
#[tokio::test]
async fn a_run_that_waited_past_the_ageing_threshold_goes_first() {
    let world = world("ageing").await;
    let todo = task(&world, 1, true).await;
    let review = task(&world, 2, true).await;
    let aged = queued_ago(&world, todo, 61).await;
    queued_ago(&world, review, 2).await;
    standing(&world, todo, "todo", "low", None).await;
    standing(&world, review, "in_review", "urgent", Some("2026-01-01")).await;
    assert_eq!(claimed_with(&world, one_slot()).await, Some(aged.id));

    // Under the threshold the ranking still rules.
    let world = self::world("not-aged").await;
    let todo = task(&world, 1, true).await;
    let review = task(&world, 2, true).await;
    queued_ago(&world, todo, 50).await;
    let expected = queued_ago(&world, review, 2).await;
    standing(&world, todo, "todo", "low", None).await;
    standing(&world, review, "in_review", "low", None).await;
    assert_eq!(claimed_with(&world, one_slot()).await, Some(expected.id));
}

/// Done when 5, with a ranking that differs from the queue order: the
/// top run is the newer, higher-priority one.
#[tokio::test]
async fn a_lower_ranked_small_run_starts_only_while_the_top_run_is_within_the_fairness_window() {
    let world = world("gap").await;
    let half = big_and_small(&world).await;
    let big = task(&world, 1, true).await;
    let small = task(&world, 2, false).await;
    let small_run = queued_ago(&world, small, 30).await;
    let top = queued_ago(&world, big, 5).await;
    standing(&world, big, "in_progress", "high", None).await;
    standing(&world, small, "in_progress", "low", None).await;
    assert_eq!(claimed_with(&world, half).await, Some(small_run.id));
    sqlx::query("update runs set status = 'queued', runner_id = null where id = ?")
        .bind(small_run.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();

    sqlx::query("update runs set created_at = ? where id = ?")
        .bind(Utc::now() - Duration::minutes(11))
        .bind(top.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(claimed_with(&world, half).await, None);
    let held = RunService::new(&world.engine.db)
        .get(small_run.id)
        .await
        .unwrap();
    assert!(
        held.wait_reason
            .unwrap()
            .starts_with("Behind KEP-1 in the queue"),
        "the reason names the run it waits behind"
    );
}

/// Done when 6: the reason names the queue position past the first.
#[tokio::test]
async fn a_waiting_run_shows_its_place_in_the_queue() {
    let world = world("position").await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    let a = queued_ago(&world, first, 6).await;
    let b = queued_ago(&world, second, 5).await;
    let none = beside_one(GIB, 500 * GIB, 8.0);
    assert_eq!(claimed_with(&world, none).await, None);
    let top = RunService::new(&world.engine.db)
        .get(a.id)
        .await
        .unwrap()
        .wait_reason
        .unwrap();
    assert!(top.starts_with("Needs "), "{top}");
    assert!(!top.contains("in the queue"), "{top}");
    let next = RunService::new(&world.engine.db)
        .get(b.id)
        .await
        .unwrap()
        .wait_reason
        .unwrap();
    assert!(next.ends_with(" · 2nd in the queue"), "{next}");
    assert!(next.starts_with("Needs "), "{next}");
}

/// Done when 8, server half: the claim carries a rank the runner orders by.
#[tokio::test]
async fn a_claim_sends_the_rank_of_its_run() {
    let world = world("rank-wire").await;
    let issue = task(&world, 1, true).await;
    queued_ago(&world, issue, 5).await;
    standing(&world, issue, "in_review", "high", Some("1970-01-11")).await;
    let (_, need) = world
        .engine
        .claim_run("r1", Some(one_slot()))
        .await
        .unwrap()
        .unwrap();
    let rank = serde_json::to_value(need).unwrap()["rank"].clone();
    assert_eq!(rank["tier"], 0);
    assert_eq!(rank["priority"], 1);
    assert_eq!(rank["dueDay"], 10);
    assert!(rank["queuedAtMs"].as_i64().unwrap() > 0);
}

/// Done when 6: say what the numbers mean.
#[test]
fn resource_reasons_say_what_free_means() {
    let gb = 1_000_000_000;
    let reported = |memory: u64, disk: u64| -> Capacity {
        serde_json::from_value(serde_json::json!({
            "memoryBytes": memory, "diskBytes": disk, "cpuCores": 4.0,
            "maxRuns": 4, "running": 1,
            "hostMemoryBytes": 2 * gb, "hostDiskBytes": 12 * gb,
            "memoryReserveBytes": gb, "diskReserveBytes": 10 * gb,
        }))
        .unwrap()
    };
    let capacity = reported(1_100_000_000, 0);
    let disk = admit(&need(gb, 300_000_000, 1.0), &capacity, 1).unwrap_err();
    assert_eq!(disk.sentence(), "Needs 0.3 GB more disk space to start");
    assert_eq!(
            disk.detail().as_deref(),
            Some("Needs about 0.3 GB. 0.0 GB is left after the 10.0 GB reserve and running builds; the disk has 12.0 GB free.")
        );
    let capacity = reported(100_000_000, 9 * gb);
    let memory = admit(&need(3_200_000_000, gb, 1.0), &capacity, 1).unwrap_err();
    assert_eq!(memory.sentence(), "Needs 3.1 GB more memory to start");
    assert_eq!(
            memory.detail().as_deref(),
            Some("Needs about 3.2 GB. 0.1 GB is left after the 1.0 GB reserve and running builds; the host has 2.0 GB free.")
        );
}
