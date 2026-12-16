-- The agent a turn returned its task to through `return_task`, and why; a
-- turn that ends this way has a reason. Carried out when the turn ends.
alter table run_turn_results add column return_to blob references agents(id) on delete set null;
alter table run_turn_results add column return_reason text;

-- The returns carried out in the task's current status, as a JSON list of
-- "<from agent id>><to agent id>": the same pair returns once per stay.
alter table issues add column turn_returns text not null default '[]';
