-- The branch an agent named for a task's pull request through `name_branch`,
-- following a convention its skills or the repository set. Null means the
-- name is made from the task's key and title. Read until the pull request is
-- opened; from then on `pr_branch` is the branch.
alter table issues add column branch_name text;
