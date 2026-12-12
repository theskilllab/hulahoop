-- Routines: a prompt Lumi is given on a schedule, in the workspace's time
-- zone, acting for the person who asked for it.
alter table workspaces add column time_zone text;          -- IANA name; null reads as UTC

create table routines (
  id blob primary key,
  workspace_id blob not null references workspaces(id),
  created_by blob references users(id) on delete set null,  -- the person it acts for
  created_job_id blob,       -- the Lumi job that created it, null when a person's token did
  name text not null,
  prompt text not null,
  every text not null,       -- 'daily' | 'weekly'
  at text not null,          -- 'HH:MM', 24-hour, in the workspace's time zone
  weekday integer,           -- 1 Monday .. 7 Sunday; null unless weekly
  active integer not null default 1,
  next_fire_at text,         -- UTC, whole seconds, 'Z'; null while stopped or deleted
  deleted_at text,
  created_at text not null,
  updated_at text not null
);
create index routines_by_workspace on routines(workspace_id, created_at);
create unique index routines_name on routines(workspace_id, lower(name)) where deleted_at is null;
create index routines_due on routines(next_fire_at) where next_fire_at is not null;
