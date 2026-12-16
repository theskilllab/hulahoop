//! Four tasks with no parent enter the line a minute apart, each owed four
//! turns whose needs come from measured history, on a runner with 8 GiB when
//! idle. Whoever entered first goes through its stages first; a later task's
//! heavy turn does not start while an earlier task's heavy turn waits.

use super::*;
use std::collections::HashMap;

/// The turns every task is owed, in order: the agent, its typical peak
/// memory, and the status the task is in for that turn.
const TURNS: [(&str, i64, &str); 4] = [
    ("Architect", 300_000_000, "todo"),
    ("Test Author", 3_100_000_000, "in_progress"),
    ("Developer", 6_800_000_000, "in_progress"),
    ("Reviewer", 200_000_000, "in_review"),
];

/// The four agents, each with three measured runs on the repository.
async fn agents(world: &World) -> Vec<Uuid> {
    let pool = &world.engine.db.pool;
    let now = Utc::now();
    let mut agents = Vec::new();
    for (index, (name, memory, _)) in TURNS.iter().enumerate() {
        let agent = Uuid::now_v7();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
            .bind(agent).bind(world.workspace).bind(name).bind(now).bind(now)
            .execute(pool).await.unwrap();
        sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
            .bind(agent).bind(world.repo).bind(now)
            .execute(pool).await.unwrap();
        for n in 0..3 {
            let past = task(world, 50 + 10 * index as i64 + n, true).await;
            measured(world, past, Some(world.repo), agent, (*memory, 1.0, 1_000)).await;
        }
        agents.push(agent);
    }
    agents
}

/// What the runner reports with `running` live, holding the needs they were
/// admitted on, out of 8 GiB.
fn reported(running: &[(Run, u64)]) -> Capacity {
    let held: u64 = running.iter().map(|(_, need)| need).sum();
    Capacity {
        max_runs: Some(16),
        running: Some(u32::try_from(running.len()).unwrap()),
        idle_memory_bytes: Some(8 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..room((8 * GIB).saturating_sub(held), 500 * GIB, 64.0)
    }
}

async fn finish(world: &World, run: Uuid) {
    sqlx::query("update runs set status = 'succeeded', finished_at = ? where id = ?")
        .bind(db::now_rfc3339())
        .bind(run)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

/// Claims until nothing starts, then ends the run that started first and
/// queues its task's next turn, until nothing is queued or going. Returns
/// `KEY agent` for each start, in order.
async fn drive(world: &World, tasks: &[Uuid], agents: &[Uuid]) -> Vec<String> {
    let names: HashMap<Uuid, &str> = agents
        .iter()
        .zip(TURNS.iter().map(|(name, _, _)| *name))
        .map(|(agent, name)| (*agent, name))
        .collect();
    let mut running: Vec<(Run, u64)> = Vec::new();
    let mut started = Vec::new();
    for _ in 0..64 {
        while let Some((run, need)) = world
            .engine
            .claim_run("r1", Some(reported(&running)))
            .await
            .unwrap()
        {
            let number = 1 + tasks.iter().position(|t| *t == run.issue_id).unwrap();
            started.push(format!("KEP-{number} {}", names[&run.agent_id]));
            running.push((run, need.memory_bytes));
        }
        if running.is_empty() {
            return started;
        }
        let (ended, _) = running.remove(0);
        finish(world, ended.id).await;
        let turn = agents.iter().position(|a| *a == ended.agent_id).unwrap();
        if let Some((_, _, status)) = TURNS.get(turn + 1) {
            standing(world, ended.issue_id, status, "medium", None).await;
            queued(world, ended.issue_id, agents[turn + 1]).await;
        }
    }
    panic!("the queue never drained: {started:?}");
}

/// The fixture of the task: the order the line gives, worked by hand. When
/// KEP-1's tests end, its Developer waits beside KEP-2's tests, and KEP-3's
/// Test Author, which would fit, waits behind KEP-1 instead of starting.
#[tokio::test]
async fn four_tasks_entered_a_minute_apart_go_through_their_stages_in_turn() {
    let world = world("four-tasks").await;
    let agents = agents(&world).await;
    let mut tasks = Vec::new();
    for number in 1..=4 {
        let issue = task(&world, number, true).await;
        standing(&world, issue, TURNS[0].2, "medium", None).await;
        let minutes = 5 - number;
        let at = (Utc::now() - Duration::minutes(minutes)).to_rfc3339();
        let mut connection = world.engine.db.pool.acquire().await.unwrap();
        IssueService::enter_line(&mut connection, issue, &at)
            .await
            .unwrap();
        let run = queued(&world, issue, agents[0]).await;
        sqlx::query("update runs set created_at = ? where id = ?")
            .bind(Utc::now() - Duration::minutes(minutes))
            .bind(run.id)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        tasks.push(issue);
    }

    let started = drive(&world, &tasks, &agents).await;
    let expected = [
        "KEP-1 Architect",
        "KEP-2 Architect",
        "KEP-3 Architect",
        "KEP-4 Architect",
        "KEP-1 Test Author",
        "KEP-2 Test Author",
        "KEP-1 Developer",
        "KEP-1 Reviewer",
        "KEP-2 Developer",
        "KEP-2 Reviewer",
        "KEP-3 Test Author",
        "KEP-4 Test Author",
        "KEP-3 Developer",
        "KEP-3 Reviewer",
        "KEP-4 Developer",
        "KEP-4 Reviewer",
    ];
    assert_eq!(started, expected);
}
