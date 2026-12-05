-- Folders on the runner's machine a repository's runs may read, and the
-- sub-folders of each that go on a run's PATH. A run asks for one and it
-- stays `pending` until a person decides it; a person's own entry is
-- approved by that act.
create table repo_tool_folders (
    id text primary key,
    repo_id text not null references repos(id) on delete cascade,
    path text not null,
    on_path text not null default '',
    why text not null default '',
    state text not null check (state in ('pending', 'approved', 'refused')),
    asked_by_run text references runs(id) on delete set null,
    asked_in_issue text references issues(id) on delete set null,
    decided_by text references users(id) on delete set null,
    created_at text not null,
    decided_at text,
    unique (repo_id, path)
);

-- Names of variables that each point at a folder of their own in the
-- repository's cache, one per line.
alter table repos add column cache_variables text not null default '';

-- The recordings table is rebuilt so its field check admits the cache
-- variables; every row is copied.
create table repo_recordings_new (
    repo_id text not null references repos(id) on delete cascade,
    field text not null check (field in ('environment', 'setup', 'format', 'cache_variables')),
    set_by text not null check (set_by in ('person', 'run', 'upgrade')),
    user_id text references users(id) on delete set null,
    run_id text references runs(id) on delete set null,
    set_at text not null,
    primary key (repo_id, field)
);
insert into repo_recordings_new (repo_id, field, set_by, user_id, run_id, set_at)
  select repo_id, field, set_by, user_id, run_id, set_at from repo_recordings;
drop table repo_recordings;
alter table repo_recordings_new rename to repo_recordings;
