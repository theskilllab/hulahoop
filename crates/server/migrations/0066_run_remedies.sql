-- A remedy Hulahoop applied to a failed run by itself: what the failure was
-- read as, by whom, and the run it started again. The chain of `next_run_id`
-- is what bounds how often a turn is run again automatically.
create table if not exists run_remedies (
    run_id blob primary key references runs(id) on delete cascade,
    issue_id blob not null references issues(id) on delete cascade,
    -- a category of decision::FAILURES
    reading text not null,
    -- 'own' or 'model'
    source text not null,
    decision_id blob references decisions(id) on delete set null,
    -- 'again', 'again_with_memory', 'again_after', 'tell_person'
    remedy text not null,
    next_run_id blob references runs(id) on delete set null,
    created_at text not null
);
create index if not exists run_remedies_by_next on run_remedies(next_run_id);

-- A queued run no runner may claim before this time.
alter table runs add column not_before text;
-- The least memory a queued run is admitted with, above its prediction.
alter table runs add column memory_floor_bytes integer;
