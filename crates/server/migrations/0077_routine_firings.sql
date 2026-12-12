-- A routine's firings: the run history, with why one failed or was skipped.
create table routine_firings (
  id blob primary key,
  routine_id blob not null references routines(id) on delete cascade,
  workspace_id blob not null,     -- lets the change feed place the row
  trigger text not null,          -- 'schedule' | 'run_now'
  status text not null,           -- 'running' | 'sent' | 'failed' | 'skipped'
  reason text,                    -- why it failed or was skipped
  job_id blob,                    -- the lumi runner job
  message_id blob,                -- the report in lumi_messages, once sent
  due_at text not null,           -- the time it stands for
  started_at text not null,
  finished_at text
);
create index routine_firings_by_routine on routine_firings(routine_id, started_at);
create unique index routine_firings_one_running on routine_firings(routine_id) where status = 'running';

alter table lumi_messages add column routine_id blob;   -- on a report: its routine (kept after the routine is deleted)
alter table lumi_messages add column title text;        -- on a report: its title
