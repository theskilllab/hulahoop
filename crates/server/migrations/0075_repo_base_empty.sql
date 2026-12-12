-- Whether the repository's base revision has no files, as the last fetch
-- found it. While it is set no onboarding task is filed: there is nothing to
-- read yet.
alter table repos add column base_empty integer not null default 0;
