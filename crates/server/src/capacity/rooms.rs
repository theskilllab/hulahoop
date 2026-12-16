//! The claim of a runner that speaks rooms. Every queued run starts light, on
//! [`LIGHT_MEMORY`], and a light run that asks for build room is granted it
//! on a later claim. Queued runs and requests stand in one line, in the
//! queue's order: a request is granted only when nothing ahead of it was
//! refused, and while one waits, queued runs start past it only up to the
//! light cap, so it still gets its room once the heavy runs end.

use super::light::{cap, LIGHT_MEMORY};
use super::predicted::Predicted;
use super::reason::Reason;
use super::standing::standing_of;
use super::{fit, Capacity, Need, Short};
use crate::engine::Engine;
use crate::model::Run;
use crate::rank::{self, Standing};
use crate::services::RunService;
use anyhow::Result;
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// What one claim hands a runner.
#[derive(Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "one per claim, moved once; the run is handed on by value as claim_run hands it"
)]
pub enum Claimed {
    /// A queued run to start, with the need it was admitted on.
    Run(Run, Need),
    /// Build room for a run the runner already has: it may now take `need`.
    Room { run_id: Uuid, need: Need },
}

/// One place in the line: a queued run, or a running one that asks for room.
enum Entry {
    Queued(Run),
    Asking(Run),
}

/// What one claim has learned on its way down the line.
struct Walk<'a> {
    runner_id: &'a str,
    capacity: Capacity,
    /// Live runs on the runner, and those holding their whole need.
    live: u32,
    heavy: u32,
    /// Every slot is taken: no queued run starts, requests are still tried.
    full: bool,
    busy: HashSet<Uuid>,
    now: DateTime<Utc>,
    predicted: Predicted,
    position: usize,
    /// The first refused request: its task's key and the memory it needs.
    holder: Option<(String, u64)>,
    /// Why the queued runs behind a refused queued run wait.
    queued_hold: Option<Reason>,
    /// What the first place in the line lacks, for the Tasks page.
    short: Option<Short>,
}

impl Engine {
    /// Hands a runner the next thing the line lets go: a queued run, started
    /// light, or the build room a running run asked for. Without a capacity
    /// or without `rooms` (a runner that does not speak rooms) it is
    /// [`Engine::claim_run`].
    pub async fn claim(
        &self,
        runner_id: &str,
        capacity: Option<Capacity>,
        rooms: bool,
    ) -> Result<Option<Claimed>> {
        let Some(capacity) = capacity.filter(|_| rooms) else {
            let claimed = self.claim_run(runner_id, capacity).await?;
            return Ok(claimed.map(|(run, need)| Claimed::Run(run, need)));
        };
        self.report_capacity(&capacity).await?;
        let service = RunService::new(&self.db);
        if capacity.pressure {
            for run in service.asking_on_runner(runner_id).await? {
                service
                    .set_room_wait(run.id, &Reason::Pressure.said(1))
                    .await?;
            }
            return Ok(None);
        }
        let mut walk = self.walk(runner_id, capacity).await?;
        for (standing, entry) in rank::order(self.line(runner_id).await?) {
            let claimed = match entry {
                Entry::Asking(run) => self.try_request(&mut walk, standing, run).await?,
                Entry::Queued(run) => self.try_queued(&mut walk, standing, run).await?,
            };
            if claimed.is_some() {
                self.note_short(None);
                return Ok(claimed);
            }
        }
        self.note_short(walk.short);
        Ok(None)
    }

    /// The start of a walk down the line for `runner_id`.
    async fn walk<'a>(&self, runner_id: &'a str, capacity: Capacity) -> Result<Walk<'a>> {
        let service = RunService::new(&self.db);
        // The runner knows its own live runs best; the table is the fallback
        // for a runner that does not say.
        let live = match capacity.running {
            Some(live) => live,
            None => u32::try_from(service.running_on(runner_id).await?).unwrap_or(0),
        };
        let heavy = match capacity.heavy {
            Some(heavy) => heavy,
            None => service.heavy_running_on(runner_id).await?,
        };
        let busy = service.tasks_with_a_running_run().await?;
        Ok(Walk {
            runner_id,
            capacity,
            live,
            heavy,
            full: capacity.full().is_some(),
            busy: busy.into_iter().collect(),
            now: Utc::now(),
            predicted: Predicted::new(),
            position: 0,
            holder: None,
            queued_hold: None,
            short: None,
        })
    }

    /// The queued runs and the runner's requests for room, each with where
    /// it stands, in no particular order.
    async fn line(&self, runner_id: &str) -> Result<Vec<(Standing, Entry)>> {
        let service = RunService::new(&self.db);
        let mut tasks: HashMap<Uuid, _> = service
            .asking_tasks(runner_id)
            .await?
            .into_iter()
            .map(|task| (task.run_id, task))
            .collect();
        let asking = service
            .asking_on_runner(runner_id)
            .await?
            .into_iter()
            .filter_map(|run| {
                let task = tasks.remove(&run.id)?;
                Some((standing_of(task, &run), Entry::Asking(run)))
            });
        let queued = self
            .queued_with_standing()
            .await?
            .into_iter()
            .map(|(standing, run)| (standing, Entry::Queued(run)));
        Ok(asking.chain(queued).collect())
    }

    /// Grants `run` its build room when nothing ahead was refused and its
    /// need fits the room left with what it already holds; otherwise tells
    /// it why it waits.
    async fn try_request(
        &self,
        walk: &mut Walk<'_>,
        standing: Standing,
        run: Run,
    ) -> Result<Option<Claimed>> {
        walk.position += 1;
        let service = RunService::new(&self.db);
        if let Some((key, _)) = &walk.holder {
            let behind = Reason::Behind { key: key.clone() };
            service
                .set_room_wait(run.id, &behind.said(walk.position))
                .await?;
            return Ok(None);
        }
        let predicted = self
            .need_of(&run, &mut walk.predicted)
            .await
            .at_least(run.memory_floor_bytes);
        let allowance = run.allowance_bytes.map_or(0, |bytes| bytes.max(0) as u64);
        let roomy = Capacity {
            memory_bytes: walk.capacity.memory_bytes.saturating_add(allowance),
            ..walk.capacity
        };
        let (mut need, narrow) = fit(predicted, &roomy, walk.heavy);
        need.rank = Some(standing.to_rank());
        let fits = walk.heavy == 0 || (need.memory_bytes <= roomy.memory_bytes && narrow.is_none());
        if fits {
            if !service.grant_room(run.id, need.memory_bytes).await? {
                return Ok(None);
            }
            self.room_granted.notify_waiters();
            tracing::info!(run_id = %run.id, memory = need.memory_bytes, "granted build room");
            return Ok(Some(Claimed::Room {
                run_id: run.id,
                need,
            }));
        }
        let reason = build_room(narrow, need.memory_bytes, &roomy);
        if walk.position == 1 {
            walk.short = short(&reason);
        }
        service
            .set_room_wait(run.id, &reason.said(walk.position))
            .await?;
        walk.holder = Some((standing.key, need.memory_bytes));
        Ok(None)
    }

    /// Starts a queued run light when the line lets it; otherwise tells it
    /// why it waits.
    async fn try_queued(
        &self,
        walk: &mut Walk<'_>,
        standing: Standing,
        run: Run,
    ) -> Result<Option<Claimed>> {
        let service = RunService::new(&self.db);
        if walk.busy.contains(&run.issue_id) {
            service.set_wait(run.id, &Reason::OtherRun.said(1)).await?;
            return Ok(None);
        }
        // A held run waits for its time with its own reason, and holds back
        // nothing behind it.
        if run.held_at(walk.now) {
            return Ok(None);
        }
        walk.position += 1;
        // The claim's report already told every queued run the slots are full.
        if walk.full {
            return Ok(None);
        }
        if let Some(reason) = self.held_back(walk).await? {
            service
                .set_wait(run.id, &reason.said(walk.position))
                .await?;
            return Ok(None);
        }
        let predicted = self
            .need_of(&run, &mut walk.predicted)
            .await
            .at_least(run.memory_floor_bytes);
        if let Err(reason) = admit_light(&predicted, &walk.capacity, walk.live) {
            if walk.position == 1 {
                walk.short = short(&reason);
            }
            service
                .set_wait(run.id, &reason.said(walk.position))
                .await?;
            walk.queued_hold = Some(Reason::Behind { key: standing.key });
            return Ok(None);
        }
        if !service
            .claim_light(run.id, walk.runner_id, LIGHT_MEMORY)
            .await?
        {
            return Ok(None);
        }
        let claimed = service.get(run.id).await?;
        // A claimed run is work begun, which a parent's status reads.
        self.follow_family(claimed.issue_id).await;
        let need = Need {
            memory_bytes: LIGHT_MEMORY,
            light: true,
            rank: Some(standing.to_rank()),
            max_cores: None,
            ..predicted
        };
        tracing::info!(run_id = %claimed.id, disk = need.disk_bytes, "claimed a run light");
        Ok(Some(Claimed::Run(claimed, need)))
    }

    /// Why a queued run waits for what is ahead of it: a refused queued run,
    /// or a request for room that would lose its room were one more light
    /// run to start. None when it may be tried.
    async fn held_back(&self, walk: &Walk<'_>) -> Result<Option<Reason>> {
        if let Some(reason) = &walk.queued_hold {
            return Ok(Some(reason.clone()));
        }
        let Some((key, needs)) = &walk.holder else {
            return Ok(None);
        };
        // The holder itself runs light too; it is not one that passed it.
        let light = RunService::new(&self.db)
            .light_running_on(walk.runner_id)
            .await?
            .saturating_sub(1);
        if light < cap(&walk.capacity, *needs) {
            return Ok(None);
        }
        Ok(Some(Reason::KeptFor { key: key.clone() }))
    }
}

/// Whether a queued run may start light: an idle runner takes it, otherwise
/// [`LIGHT_MEMORY`] and its predicted disk must fit what is left.
fn admit_light(predicted: &Need, capacity: &Capacity, live: u32) -> Result<(), Reason> {
    if live == 0 {
        return Ok(());
    }
    if LIGHT_MEMORY > capacity.memory_bytes {
        return Err(Reason::Memory {
            needs: LIGHT_MEMORY,
            left: capacity.memory_bytes,
            reserve: capacity.memory_reserve_bytes,
            host_free: capacity.host_memory_bytes,
            cores: None,
        });
    }
    if predicted.disk_bytes > capacity.disk_bytes {
        return Err(Reason::Disk {
            needs: predicted.disk_bytes,
            left: capacity.disk_bytes,
            reserve: capacity.disk_reserve_bytes,
            host_free: capacity.host_disk_bytes,
        });
    }
    Ok(())
}

/// Why a request for `needs` bytes waits in `roomy`, the room left with what
/// the run already holds: the figures of a run too narrow to start when
/// [`fit`] said so.
fn build_room(narrow: Option<Reason>, needs: u64, roomy: &Capacity) -> Reason {
    match narrow {
        Some(Reason::Memory {
            needs,
            left,
            reserve,
            host_free,
            cores,
        }) => Reason::BuildRoom {
            needs,
            left,
            reserve,
            host_free,
            cores,
        },
        _ => Reason::BuildRoom {
            needs,
            left: roomy.memory_bytes,
            reserve: roomy.memory_reserve_bytes,
            host_free: roomy.host_memory_bytes,
            cores: None,
        },
    }
}

/// What a refusal at the head of the line lacks, for the Tasks page.
fn short(reason: &Reason) -> Option<Short> {
    reason.short().map(|(of, bytes)| Short {
        of,
        bytes,
        reason: reason.sentence(),
    })
}
