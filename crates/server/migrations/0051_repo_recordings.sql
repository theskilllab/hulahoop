-- Who set a repository's environment and each of its two commands, and when.
-- A row with set_by 'person' is one a run never replaces.
create table repo_recordings (
    repo_id text not null references repos(id) on delete cascade,
    field text not null check (field in ('environment', 'setup', 'format')),
    set_by text not null check (set_by in ('person', 'run', 'upgrade')),
    user_id text references users(id) on delete set null,
    run_id text references runs(id) on delete set null,
    set_at text not null,
    primary key (repo_id, field)
);
-- What was recorded before this table: nobody knows which run did it.
insert into repo_recordings (repo_id, field, set_by, set_at)
  select id, 'environment', 'upgrade', created_at from repos where environment is not null;
insert into repo_recordings (repo_id, field, set_by, set_at)
  select id, 'setup', 'upgrade', commands_recorded_at from repos where commands_recorded_at is not null;
insert into repo_recordings (repo_id, field, set_by, set_at)
  select id, 'format', 'upgrade', commands_recorded_at from repos where commands_recorded_at is not null;
