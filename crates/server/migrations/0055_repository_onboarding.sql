-- When the repository's onboarding finished; while null, only its onboarding
-- task starts runs there.
alter table repos add column onboarded_at text;
-- Every repository added so far is being worked in already.
update repos set onboarded_at = created_at;
-- The repository a task onboards; null for every other task.
alter table issues add column onboards_repo_id text references repos(id) on delete set null;
create index issues_onboards_repo on issues (onboards_repo_id) where onboards_repo_id is not null;
