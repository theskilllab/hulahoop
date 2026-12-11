-- Lumi's open question on a task: a comment by Lumi that waits in the Inbox
-- until a person answers it. At most one per task; null when none is open.
alter table issues add column lumi_question_id blob references comments(id) on delete set null;
