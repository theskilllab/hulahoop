-- Why a run stopped, as a name (hulahoop_core::StopKind). The server decides
-- a run's retry and whether it counts toward the run cap from it, never from
-- the wording of runs.error. Existing rows are read once from that wording,
-- so the sweep behaves the same across the upgrade.
alter table runs add column stop_kind text;
update runs set stop_kind = 'host_lost'         where status = 'failed' and error like 'the runner stopped heartbeating%';
update runs set stop_kind = 'memory_queued'     where status = 'failed' and error like 'the host ran out of memory%';
update runs set stop_kind = 'memory_lone'       where status = 'failed' and error like 'this run was stopped because the host ran out of memory%';
update runs set stop_kind = 'tools_unreachable' where status = 'failed' and error like 'the run could not reach Hulahoop''s tools%';
update runs set stop_kind = 'setup'             where status = 'failed' and error like 'The repository''s setup command%';
update runs set stop_kind = 'report_refused'    where status = 'failed' and error like 'the server refused the runner''s report%';
update runs set stop_kind = 'server_error'      where status = 'failed' and error like 'the server could not finish this run%';
update runs set stop_kind = 'timeout'           where status = 'timed_out';
