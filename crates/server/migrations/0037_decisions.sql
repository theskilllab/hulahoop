-- What a decision model read, and whether Hulahoop acted on it. One row per
-- question asked: how a turn ended, whether it needs a person, why a run failed.
-- Kept whether or not the answer was used, so the readings can be compared with
-- what the markers said before the model is trusted with more.
create table if not exists decisions (
    id blob primary key,
    run_id blob not null references runs(id) on delete cascade,
    issue_id blob not null references issues(id) on delete cascade,
    -- `turn_ending`, `needs_person` or `failure`.
    kind text not null,
    -- The answer the model gave: an option key, or `yes` / `no`. Null when it
    -- gave none (an error, a timeout, a refusal).
    answer text,
    -- The probability of that answer, 0 to 1.
    probability real,
    -- What Hulahoop's own reading said (a marker, a keyword match), when it had one.
    marker text,
    -- 1 when Hulahoop acted on the model's answer.
    used integer not null default 0,
    model text not null,
    latency_ms integer not null default 0,
    cost_usd real,
    error text,
    created_at text not null
);
create index if not exists decisions_by_run on decisions(run_id);
