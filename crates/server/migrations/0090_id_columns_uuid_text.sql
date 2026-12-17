-- Every column that holds a 16-byte id is declared `uuid_text`, so that
-- sea-orm-cli types it `Uuid` (HUL-153). The stored value does not change:
-- 16 bytes, as sqlx's `Uuid` writes them.
--
-- SQLite cannot alter a column's type, so this edits the stored `create table`
-- text under `writable_schema` instead of rebuilding the tables. No row is
-- written: `text` and `uuid_text` share TEXT affinity, and TEXT affinity keeps a
-- blob as it is, so rows and index entries stay byte-identical. Indexes,
-- triggers and foreign keys are not touched.
--
-- This changes tables against HUL-44's "no table changes" rule, by Reza's
-- decision on HUL-153 (B1, 2026-12-17).
--
-- Each snippet is the column name, one space and the old type, with the
-- character stored on each side, so `id text` cannot match inside
-- `author_id text`.
--
-- Columns that stay as declared, because they hold text or a number:
--   comments.author_id, issues.assignee_id, runs.runner_id,
--   runs.connector_id, cost_plans.connector_id (text names, not ids);
--   releases.github_release_id (GitHub's number);
--   repo_recordings.set_by, memories.scope_ref (text).
-- `checkouts.owner_id` becomes `uuid_text`: no code reads the table, and its
-- owners, tasks and runs, have 16-byte ids.

pragma writable_schema = on;

update sqlite_schema set sql = replace(sql, ' agent_id text ', ' agent_id uuid_text ') where type = 'table' and name = 'agent_preflight';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'agent_preflight';
update sqlite_schema set sql = replace(sql, ' agent_id text ', ' agent_id uuid_text ') where type = 'table' and name = 'agent_skills';
update sqlite_schema set sql = replace(sql, ' skill_id text ', ' skill_id uuid_text ') where type = 'table' and name = 'agent_skills';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'agents';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'agents';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'api_tokens';
update sqlite_schema set sql = replace(sql, ' user_id blob ', ' user_id uuid_text ') where type = 'table' and name = 'api_tokens';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'approvals';
update sqlite_schema set sql = replace(sql, ' issue_id text ', ' issue_id uuid_text ') where type = 'table' and name = 'approvals';
update sqlite_schema set sql = replace(sql, ' run_id text ', ' run_id uuid_text ') where type = 'table' and name = 'approvals';
update sqlite_schema set sql = replace(sql, ' approved_by text ', ' approved_by uuid_text ') where type = 'table' and name = 'approvals';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'artifact_files';
update sqlite_schema set sql = replace(sql, ' artifact_id blob ', ' artifact_id uuid_text ') where type = 'table' and name = 'artifact_files';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'artifacts';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'artifacts';
update sqlite_schema set sql = replace(sql, ' project_id text ', ' project_id uuid_text ') where type = 'table' and name = 'artifacts';
update sqlite_schema set sql = replace(sql, ' milestone_id text ', ' milestone_id uuid_text ') where type = 'table' and name = 'artifacts';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'artifacts';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'checkouts';
update sqlite_schema set sql = replace(sql, ' project_id text ', ' project_id uuid_text ') where type = 'table' and name = 'checkouts';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'checkouts';
update sqlite_schema set sql = replace(sql, ' owner_id text ', ' owner_id uuid_text ') where type = 'table' and name = 'checkouts';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'comments';
update sqlite_schema set sql = replace(sql, ' issue_id text ', ' issue_id uuid_text ') where type = 'table' and name = 'comments';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'comments';
update sqlite_schema set sql = replace(sql, ' answers_comment_id blob ', ' answers_comment_id uuid_text ') where type = 'table' and name = 'comments';
update sqlite_schema set sql = replace(sql, ' replies_to_comment_id blob ', ' replies_to_comment_id uuid_text ') where type = 'table' and name = 'comments';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'connectors';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'cost_plans';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'cost_settings';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'decisions';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'decisions';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'decisions';
update sqlite_schema set sql = replace(sql, ' created_by blob ', ' created_by uuid_text ') where type = 'table' and name = 'invites';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'issue_events';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'issue_events';
update sqlite_schema set sql = replace(sql, ' actor_id blob ', ' actor_id uuid_text ') where type = 'table' and name = 'issue_events';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'issue_links';
update sqlite_schema set sql = replace(sql, ' linked_id blob ', ' linked_id uuid_text ') where type = 'table' and name = 'issue_links';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'issue_repo_choices';
update sqlite_schema set sql = replace(sql, ' repo_id blob ', ' repo_id uuid_text ') where type = 'table' and name = 'issue_repo_choices';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'issue_repo_choices';
update sqlite_schema set sql = replace(sql, ' agent_id blob ', ' agent_id uuid_text ') where type = 'table' and name = 'issue_repo_choices';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' project_id text ', ' project_id uuid_text ') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' milestone_id text ', ' milestone_id uuid_text ') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' pinned_comment_id text,', ' pinned_comment_id uuid_text,') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' current_run_id text,', ' current_run_id uuid_text,') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' onboards_repo_id text ', ' onboards_repo_id uuid_text ') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' lumi_question_id blob ', ' lumi_question_id uuid_text ') where type = 'table' and name = 'issues';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'lumi_messages';
update sqlite_schema set sql = replace(sql, ' workspace_id blob ', ' workspace_id uuid_text ') where type = 'table' and name = 'lumi_messages';
update sqlite_schema set sql = replace(sql, ' job_id blob ', ' job_id uuid_text ') where type = 'table' and name = 'lumi_messages';
update sqlite_schema set sql = replace(sql, ' asked_by blob ', ' asked_by uuid_text ') where type = 'table' and name = 'lumi_messages';
update sqlite_schema set sql = replace(sql, ' answer_job_id blob,', ' answer_job_id uuid_text,') where type = 'table' and name = 'lumi_messages';
update sqlite_schema set sql = replace(sql, ' routine_id blob,', ' routine_id uuid_text,') where type = 'table' and name = 'lumi_messages';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'mcp_calls';
update sqlite_schema set sql = replace(sql, ' workspace_id blob ', ' workspace_id uuid_text ') where type = 'table' and name = 'mcp_calls';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'mcp_calls';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'mcp_calls';
update sqlite_schema set sql = replace(sql, ' user_id blob ', ' user_id uuid_text ') where type = 'table' and name = 'mcp_calls';
update sqlite_schema set sql = replace(sql, ' lumi_job_id blob,', ' lumi_job_id uuid_text,') where type = 'table' and name = 'mcp_calls';
update sqlite_schema set sql = replace(sql, ' artifact_id blob)', ' artifact_id uuid_text)') where type = 'table' and name = 'mcp_calls';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'memories';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'memories';
update sqlite_schema set sql = replace(sql, ' source_issue_id text ', ' source_issue_id uuid_text ') where type = 'table' and name = 'memories';
update sqlite_schema set sql = replace(sql, ' source_run_id text ', ' source_run_id uuid_text ') where type = 'table' and name = 'memories';
update sqlite_schema set sql = replace(sql, ' source_comment_id text ', ' source_comment_id uuid_text ') where type = 'table' and name = 'memories';
update sqlite_schema set sql = replace(sql, ' replaced_by text ', ' replaced_by uuid_text ') where type = 'table' and name = 'memories';
update sqlite_schema set sql = replace(sql, ' private_to text ', ' private_to uuid_text ') where type = 'table' and name = 'memories';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'milestones';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'milestones';
update sqlite_schema set sql = replace(sql, ' project_id text ', ' project_id uuid_text ') where type = 'table' and name = 'milestones';
update sqlite_schema set sql = replace(sql, ' user_id blob ', ' user_id uuid_text ') where type = 'table' and name = 'personal_tokens';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'projects';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'projects';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'pull_request_comments';
update sqlite_schema set sql = replace(sql, ' repo_id blob ', ' repo_id uuid_text ') where type = 'table' and name = 'pull_request_comments';
update sqlite_schema set sql = replace(sql, ' repo_id blob ', ' repo_id uuid_text ') where type = 'table' and name = 'pull_request_repos';
update sqlite_schema set sql = replace(sql, ' repo_id blob ', ' repo_id uuid_text ') where type = 'table' and name = 'pull_requests';
update sqlite_schema set sql = replace(sql, ' release_id blob ', ' release_id uuid_text ') where type = 'table' and name = 'release_left_out';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'release_left_out';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'release_writings';
update sqlite_schema set sql = replace(sql, ' workspace_id blob ', ' workspace_id uuid_text ') where type = 'table' and name = 'release_writings';
update sqlite_schema set sql = replace(sql, ' repo_id blob ', ' repo_id uuid_text ') where type = 'table' and name = 'release_writings';
update sqlite_schema set sql = replace(sql, ' job_id blob,', ' job_id uuid_text,') where type = 'table' and name = 'release_writings';
update sqlite_schema set sql = replace(sql, ' asked_by blob,', ' asked_by uuid_text,') where type = 'table' and name = 'release_writings';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'releases';
update sqlite_schema set sql = replace(sql, ' workspace_id blob ', ' workspace_id uuid_text ') where type = 'table' and name = 'releases';
update sqlite_schema set sql = replace(sql, ' milestone_id blob ', ' milestone_id uuid_text ') where type = 'table' and name = 'releases';
update sqlite_schema set sql = replace(sql, ' repo_id blob ', ' repo_id uuid_text ') where type = 'table' and name = 'releases';
update sqlite_schema set sql = replace(sql, ' created_by blob,', ' created_by uuid_text,') where type = 'table' and name = 'releases';
update sqlite_schema set sql = replace(sql, ' published_by blob,', ' published_by uuid_text,') where type = 'table' and name = 'releases';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'repo_commits';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'repo_locks';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'repo_recordings';
update sqlite_schema set sql = replace(sql, ' user_id text ', ' user_id uuid_text ') where type = 'table' and name = 'repo_recordings';
update sqlite_schema set sql = replace(sql, ' run_id text ', ' run_id uuid_text ') where type = 'table' and name = 'repo_recordings';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'repo_tags';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'repo_tool_folders';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'repo_tool_folders';
update sqlite_schema set sql = replace(sql, ' asked_by_run text ', ' asked_by_run uuid_text ') where type = 'table' and name = 'repo_tool_folders';
update sqlite_schema set sql = replace(sql, ' decided_by text ', ' decided_by uuid_text ') where type = 'table' and name = 'repo_tool_folders';
update sqlite_schema set sql = replace(sql, ' asked_in_issue text ', ' asked_in_issue uuid_text ') where type = 'table' and name = 'repo_tool_folders';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'repos';
update sqlite_schema set sql = replace(sql, ' project_id text ', ' project_id uuid_text ') where type = 'table' and name = 'repos';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'reviews';
update sqlite_schema set sql = replace(sql, ' issue_id text ', ' issue_id uuid_text ') where type = 'table' and name = 'reviews';
update sqlite_schema set sql = replace(sql, ' reviewed_run_id text ', ' reviewed_run_id uuid_text ') where type = 'table' and name = 'reviews';
update sqlite_schema set sql = replace(sql, ' reviewer_run_id text ', ' reviewer_run_id uuid_text ') where type = 'table' and name = 'reviews';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'routine_firings';
update sqlite_schema set sql = replace(sql, ' routine_id blob ', ' routine_id uuid_text ') where type = 'table' and name = 'routine_firings';
update sqlite_schema set sql = replace(sql, ' workspace_id blob ', ' workspace_id uuid_text ') where type = 'table' and name = 'routine_firings';
update sqlite_schema set sql = replace(sql, ' job_id blob,', ' job_id uuid_text,') where type = 'table' and name = 'routine_firings';
update sqlite_schema set sql = replace(sql, ' message_id blob,', ' message_id uuid_text,') where type = 'table' and name = 'routine_firings';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'routines';
update sqlite_schema set sql = replace(sql, ' workspace_id blob ', ' workspace_id uuid_text ') where type = 'table' and name = 'routines';
update sqlite_schema set sql = replace(sql, ' created_by blob ', ' created_by uuid_text ') where type = 'table' and name = 'routines';
update sqlite_schema set sql = replace(sql, ' created_job_id blob,', ' created_job_id uuid_text,') where type = 'table' and name = 'routines';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'run_events';
update sqlite_schema set sql = replace(sql, ' run_id text ', ' run_id uuid_text ') where type = 'table' and name = 'run_events';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'run_readings';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'run_remedies';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'run_remedies';
update sqlite_schema set sql = replace(sql, ' decision_id blob ', ' decision_id uuid_text ') where type = 'table' and name = 'run_remedies';
update sqlite_schema set sql = replace(sql, ' next_run_id blob ', ' next_run_id uuid_text ') where type = 'table' and name = 'run_remedies';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'run_turn_results';
update sqlite_schema set sql = replace(sql, ' repo_id blob ', ' repo_id uuid_text ') where type = 'table' and name = 'run_turn_results';
update sqlite_schema set sql = replace(sql, ' return_to blob ', ' return_to uuid_text ') where type = 'table' and name = 'run_turn_results';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'runner_jobs';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'runner_jobs';
update sqlite_schema set sql = replace(sql, ' issue_id text ', ' issue_id uuid_text ') where type = 'table' and name = 'runner_jobs';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'runs';
update sqlite_schema set sql = replace(sql, ' issue_id text ', ' issue_id uuid_text ') where type = 'table' and name = 'runs';
update sqlite_schema set sql = replace(sql, ' repo_id text ', ' repo_id uuid_text ') where type = 'table' and name = 'runs';
update sqlite_schema set sql = replace(sql, ' agent_id text ', ' agent_id uuid_text ') where type = 'table' and name = 'runs';
update sqlite_schema set sql = replace(sql, ' parent_run_id text ', ' parent_run_id uuid_text ') where type = 'table' and name = 'runs';
update sqlite_schema set sql = replace(sql, ' reply_to_comment_id blob ', ' reply_to_comment_id uuid_text ') where type = 'table' and name = 'runs';
update sqlite_schema set sql = replace(sql, ' user_id blob ', ' user_id uuid_text ') where type = 'table' and name = 'sessions';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'skills';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'skills';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'split_proposals';
update sqlite_schema set sql = replace(sql, ' workspace_id blob ', ' workspace_id uuid_text ') where type = 'table' and name = 'split_proposals';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'split_proposals';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'split_proposals';
update sqlite_schema set sql = replace(sql, ' agent_id blob,', ' agent_id uuid_text,') where type = 'table' and name = 'split_proposals';
update sqlite_schema set sql = replace(sql, ' comment_id blob,', ' comment_id uuid_text,') where type = 'table' and name = 'split_proposals';
update sqlite_schema set sql = replace(sql, ' decided_by blob,', ' decided_by uuid_text,') where type = 'table' and name = 'split_proposals';
update sqlite_schema set sql = replace(sql, ' id blob ', ' id uuid_text ') where type = 'table' and name = 'task_proposals';
update sqlite_schema set sql = replace(sql, ' workspace_id blob ', ' workspace_id uuid_text ') where type = 'table' and name = 'task_proposals';
update sqlite_schema set sql = replace(sql, ' project_id blob ', ' project_id uuid_text ') where type = 'table' and name = 'task_proposals';
update sqlite_schema set sql = replace(sql, ' issue_id blob ', ' issue_id uuid_text ') where type = 'table' and name = 'task_proposals';
update sqlite_schema set sql = replace(sql, ' run_id blob ', ' run_id uuid_text ') where type = 'table' and name = 'task_proposals';
update sqlite_schema set sql = replace(sql, ' agent_id blob,', ' agent_id uuid_text,') where type = 'table' and name = 'task_proposals';
update sqlite_schema set sql = replace(sql, ' task_id blob ', ' task_id uuid_text ') where type = 'table' and name = 'task_proposals';
update sqlite_schema set sql = replace(sql, ' decided_by blob,', ' decided_by uuid_text,') where type = 'table' and name = 'task_proposals';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'users';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'workflows';
update sqlite_schema set sql = replace(sql, ' workspace_id text ', ' workspace_id uuid_text ') where type = 'table' and name = 'workspace_members';
update sqlite_schema set sql = replace(sql, ' user_id text ', ' user_id uuid_text ') where type = 'table' and name = 'workspace_members';
update sqlite_schema set sql = replace(sql, ' id text ', ' id uuid_text ') where type = 'table' and name = 'workspaces';

-- Re-read the edited schema on this connection.
pragma writable_schema = reset;

-- A schema edit does not tell other connections; ordinary DDL does. The same
-- table is the guard: its check fails the migration, and rolls everything
-- back, if an id column was missed (named `id` or `*_id` and not one of the
-- exceptions above, or one of the other id names).
create table redeclare_guard (left_over integer not null check (left_over = 0));
insert into redeclare_guard
select count(*) from sqlite_schema s join pragma_table_info(s.name) c
 where s.type = 'table'
   and s.name not like 'sqlite\_%' escape '\'
   and s.name not like '\_sqlx\_%' escape '\'
   and s.name not like 'memories\_fts%' escape '\'
   and s.name <> 'redeclare_guard'
   and (
        ((c.name = 'id' or c.name like '%\_id' escape '\')
         and s.name || '.' || c.name not in (
             'comments.author_id', 'issues.assignee_id', 'runs.runner_id',
             'runs.connector_id', 'cost_plans.connector_id', 'releases.github_release_id'))
        or (c.name in ('asked_by', 'created_by', 'decided_by', 'published_by',
                       'approved_by', 'replaced_by', 'return_to', 'asked_by_run',
                       'private_to', 'asked_in_issue'))
       )
   and lower(c.type) <> 'uuid_text';
drop table redeclare_guard;
