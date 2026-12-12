-- How many commits the base branch has that a pull request's branch lacks,
-- from GitHub's compare call; null when not known, closed or merged.
alter table pull_requests add column behind_by integer;
