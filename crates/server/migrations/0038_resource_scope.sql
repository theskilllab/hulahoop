-- What a run's peak memory and cores were measured over. Until now the runner
-- sampled the agent's own process group, and both harnesses start the commands
-- they run (builds, tests) in groups of their own: a reviewer whose builds held
-- 4 GB was recorded at 125 MB. Runs measured over everything they started say
-- `tree` here, and only those feed the prediction of what the next run needs.
-- Older rows keep their numbers and are left out.
alter table runs add column resource_scope text;

-- The most memory one process of the run held, and how many cores the run
-- was allowed when its memory peaked. Runs share the cores, and a build's
-- memory follows the jobs it runs at once: a run measured with eight cores
-- is expected to need less with two, but never less than its largest process.
alter table runs add column peak_process_bytes integer;
alter table runs add column cores_allowed real;
