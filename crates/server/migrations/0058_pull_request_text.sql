-- The title and description an agent gave for a task's pull request through
-- `describe_pull_request`. Null means the default: the task's title, and the
-- run's summary followed by the reviewer's verdict.
alter table issues add column pr_title text;
alter table issues add column pr_description text;
