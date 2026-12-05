-- A note can belong to one repository, and a repository has one onboarding
-- note: how to work there. `scope_ref` is the repository id for `repository`.
--
-- SQLite cannot alter a `check`, so the table is rebuilt. The rowid is copied:
-- note file names (`<rowid>-slug.md`) and `memories_fts` hang on it.

create table memories_v2 (
    id text primary key,
    workspace_id text not null references workspaces(id) on delete cascade,
    scope text not null
        check (scope in ('workspace', 'project', 'person', 'agent', 'repository')),
    scope_ref text not null default '',
    kind text not null
        check (kind in ('decision', 'convention', 'preference', 'fact', 'gotcha', 'onboarding')),
    title text not null,
    body text not null,
    source_issue_id text references issues(id) on delete set null,
    source_run_id text references runs(id) on delete set null,
    source_comment_id text references comments(id) on delete set null,
    author text not null default '',
    created_at text not null,
    updated_at text not null,
    last_used_at text,
    use_count integer not null default 0,
    replaced_by text references memories(id) on delete set null,
    archived_at text,
    check (kind <> 'onboarding' or scope = 'repository')
);

insert into memories_v2 (
    rowid, id, workspace_id, scope, scope_ref, kind, title, body, source_issue_id,
    source_run_id, source_comment_id, author, created_at, updated_at, last_used_at,
    use_count, replaced_by, archived_at
)
select
    rowid, id, workspace_id, scope, scope_ref, kind, title, body, source_issue_id,
    source_run_id, source_comment_id, author, created_at, updated_at, last_used_at,
    use_count, replaced_by, archived_at
from memories;

drop table memories;
alter table memories_v2 rename to memories;

create index memories_scope on memories (workspace_id, scope, scope_ref);

create trigger memories_fts_insert after insert on memories begin
    insert into memories_fts (rowid, title, body) values (new.rowid, new.title, new.body);
end;
create trigger memories_fts_delete after delete on memories begin
    insert into memories_fts (memories_fts, rowid, title, body)
        values ('delete', old.rowid, old.title, old.body);
end;
create trigger memories_fts_update after update of title, body on memories begin
    insert into memories_fts (memories_fts, rowid, title, body)
        values ('delete', old.rowid, old.title, old.body);
    insert into memories_fts (rowid, title, body) values (new.rowid, new.title, new.body);
end;

insert into memories_fts (memories_fts) values ('rebuild');
