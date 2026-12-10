-- Lumi calls the person tools as the asking person: its calls are recorded
-- with caller 'lumi' and the question's job, so the panel can show what it
-- read and did.
alter table mcp_calls add column lumi_job_id blob;
create index if not exists mcp_calls_by_lumi_job on mcp_calls(lumi_job_id, created_at);

-- On a question row: who asked, and the job that answers it.
alter table lumi_messages add column asked_by blob references users(id) on delete set null;
alter table lumi_messages add column answer_job_id blob;
