-- Release notes written for a repository and one set of ticked tasks. Kept
-- beside the drafts and never copied into `releases.notes`, so a person's
-- edit is never replaced; the same set of tasks finds the same text again.
create table release_writings (
    id blob primary key,
    workspace_id blob not null,
    repo_id blob not null references repos(id) on delete cascade,
    -- sha256 of the repository id and the ticked task ids, sorted.
    input_key text not null,
    task_count integer not null,
    -- writing | ready | failed
    status text not null,
    notes text,
    reason text,
    -- The job whose answer is accepted.
    job_id blob,
    asked_by blob,
    started_at text not null,
    finished_at text
);
create unique index release_writings_one_set on release_writings (repo_id, input_key);
create index release_writings_started on release_writings (repo_id, started_at);
