-- A task an agent proposed while it worked on another: a follow-up, a bug it
-- noticed, debt. It is not a task until a person accepts it, so it takes no
-- key and shows on no board. A dismissed one is kept, so the same idea is not
-- filed again.
create table if not exists task_proposals (
    id blob primary key,
    workspace_id blob not null references workspaces(id) on delete cascade,
    project_id blob references projects(id) on delete set null,
    -- Where it came from. The proposal outlives the task and the run.
    issue_id blob references issues(id) on delete set null,
    run_id blob references runs(id) on delete set null,
    agent_id blob,
    title text not null,
    body text not null,
    -- One line: why the agent thinks this is worth a task.
    reason text not null,
    state text not null default 'open' check (state in ('open', 'accepted', 'dismissed')),
    -- The task an accepted proposal became.
    task_id blob references issues(id) on delete set null,
    decided_by blob,
    decided_at text,
    created_at text not null
);
create index if not exists task_proposals_by_workspace on task_proposals(workspace_id, state);
