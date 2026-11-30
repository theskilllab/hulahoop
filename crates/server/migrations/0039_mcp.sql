-- What a run said through MCP tools instead of closing-message markers. Applied
-- by the run's completion, where it wins over the runner's marker reading.
create table if not exists run_turn_results (
    run_id blob primary key references runs(id) on delete cascade,
    -- done | approved | changes_requested; cleared by a later question.
    verdict text,
    -- Cleared by a later verdict.
    question text,
    commit_title text,
    -- Notes `save_note` saved for this run, capped like marker lines.
    notes_saved integer not null default 0,
    updated_at text not null
);

-- Every MCP `tools/call`, so a person can see what an agent did through tools.
create table if not exists mcp_calls (
    id blob primary key,
    workspace_id blob references workspaces(id) on delete cascade,
    run_id blob references runs(id) on delete cascade,
    issue_id blob references issues(id) on delete cascade,
    user_id blob references users(id) on delete set null,
    -- 'run' | 'person'
    caller text not null,
    tool text not null,
    -- JSON, cut to 4096 bytes.
    arguments text not null,
    ok integer not null,
    error text,
    created_at text not null
);
create index if not exists mcp_calls_by_issue on mcp_calls(issue_id, created_at);
create index if not exists mcp_calls_by_run on mcp_calls(run_id, created_at);
