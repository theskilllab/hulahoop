-- The decision model's reading of why a run that was handed to a person
-- failed: the kind of cause, the line of the run's output that shows it, and
-- the action that fits. One row per run that got a sure reading; a run with
-- none has no row. It is shown only, and nothing in the engine acts on it.
create table if not exists run_readings (
    run_id blob primary key references runs(id) on delete cascade,
    -- A `stuck_cause` answer key, such as `conflict` or `auth`.
    cause text not null,
    -- The chosen line, redacted, exactly as it was sent to the model.
    quote text not null,
    -- Where the line was: `error`, `setup_log` or `output`.
    quote_from text not null,
    -- A `stuck_action` answer key, when the model was sure of one.
    action text,
    model text not null,
    -- The lower of the cause's and the line's probabilities.
    probability real not null,
    created_at text not null
);
