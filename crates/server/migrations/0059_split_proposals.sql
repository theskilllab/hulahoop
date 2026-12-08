-- A split a planning turn proposed for its task. It is not sub-tasks until a
-- person accepts it. One row is one decision: accepted whole or not at all.
create table split_proposals (
    id blob primary key,
    workspace_id blob not null references workspaces(id) on delete cascade,
    issue_id blob not null references issues(id) on delete cascade,
    run_id blob references runs(id) on delete set null,
    agent_id blob,
    -- The pinned question a person answers; the proposal can be accepted only
    -- while the task is blocked on it.
    comment_id blob,
    reason text not null,
    -- The proposed sub-tasks in starting order, as JSON (see split_proposals.rs).
    entries text not null,
    state text not null default 'open' check (state in ('open', 'accepted', 'dismissed')),
    -- Why it was dismissed: the person's answer, or what replaced it.
    dismiss_reason text,
    decided_by blob,
    decided_at text,
    created_at text not null
);
create index split_proposals_by_issue on split_proposals(issue_id, state);
create unique index split_proposals_one_per_run on split_proposals(run_id) where run_id is not null;
