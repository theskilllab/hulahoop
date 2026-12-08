-- Bumped whenever a row's secret is replaced, so a live run can learn that
-- another run refreshed the sign-in without the server opening the vault.
alter table connectors add column login_version integer not null default 0;
