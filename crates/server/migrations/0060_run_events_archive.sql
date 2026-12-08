-- When a run's events were moved out of `run_events` into the run's folder
-- (`events.jsonl.gz`). Null while they are still rows. Adding a nullable
-- column touches no row, so start-up stays fast on a large table.
alter table runs add column events_archived_at text;

-- The background move looks for ended runs not moved yet, oldest first.
create index if not exists runs_events_unarchived on runs(created_at) where events_archived_at is null;
