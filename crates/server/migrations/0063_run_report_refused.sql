-- What the server answered when it could not read a running run's report of
-- its own end, so the reaper can name that instead of a silent runner.
alter table runs add column report_refused text;
