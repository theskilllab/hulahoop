//! Periodic upkeep: runs and Lumi jobs whose runner went away.

use super::*;

impl Engine {
    /// A crashed runner cannot acknowledge its claimed question. Allow the
    /// harness's ten-minute wall clock plus two minutes for setup and transport.
    pub async fn reap_lumi_jobs(&self) -> Result<()> {
        let cutoff = (Utc::now() - chrono::Duration::minutes(12)).to_rfc3339();
        let stale: Vec<(Uuid,)> = sqlx::query_as(
            "select id from runner_jobs where kind = 'lumi' and status = 'running' and claimed_at < ?",
        )
        .bind(cutoff)
        .fetch_all(&self.db.pool)
        .await?;
        for (id,) in stale {
            self.complete_job(
                id,
                serde_json::Value::Null,
                Some("the runner stopped before Lumi finished answering".into()),
            )
            .await?;
        }
        Ok(())
    }

    /// A runner that stops heartbeating leaves runs `running` forever. The server
    /// is the one process that sees every heartbeat, so it declares them dead.
    pub async fn reap_dead_runs(&self) -> Result<Vec<Run>> {
        let threshold = Utc::now() - chrono::Duration::seconds(hulahoop_core::HEARTBEAT_DEAD_SECS);
        let dead: Vec<Run> = sqlx::query_as(
            "select * from runs where status = 'running' and (last_heartbeat_at is null or last_heartbeat_at < ?)",
        )
        .bind(threshold.to_rfc3339())
        .fetch_all(&self.db.pool)
        .await?;
        for run in &dead {
            if let Some(pgid) = run.pgid {
                kill_process_group(pgid as i32);
            }
            // A runner that died after streaming its transcript still spent what
            // the stream says, so the row carries those tokens rather than zero.
            let usage = self.run_usage(run, None).await;
            let (tokens_in, tokens_out) = (usage.input_total(), usage.output);
            sqlx::query("update runs set status = 'failed', finished_at = ?, error = 'the runner stopped heartbeating, so the run was declared dead', tokens_in = ?, tokens_out = ? where id = ?")
                .bind(crate::db::now_rfc3339())
                .bind(tokens_in)
                .bind(tokens_out)
                .bind(run.id)
                .execute(&self.db.pool)
                .await?;
            persist_run_metrics(
                &self.db,
                run,
                &usage,
                Some("the runner stopped heartbeating"),
            )
            .await?;
            self.publish_diff(run.id);
        }
        Ok(dead)
    }
}
