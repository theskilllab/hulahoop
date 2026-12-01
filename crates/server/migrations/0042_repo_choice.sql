-- The repository a turn named through `choose_repository`; applied when the turn hands on.
alter table run_turn_results add column repo_id blob references repos(id) on delete set null;
alter table run_turn_results add column repo_reason text;

-- The repository an agent chose for a task, while that choice stands.
create table if not exists issue_repo_choices (
    issue_id blob primary key references issues(id) on delete cascade,
    repo_id blob not null references repos(id) on delete cascade,
    run_id blob references runs(id) on delete set null,
    agent_id blob not null,
    reason text not null,
    -- The task's status when the choice was applied; moving back into it reopens the choice.
    status text not null,
    created_at text not null
);
