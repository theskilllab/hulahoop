-- A person's Start lets a task past what it waits for, for good. Tasks that
-- had a run before this column existed keep the freedom the old rule gave.
alter table issues add column let_through_at text;
update issues set let_through_at =
       (select min(r.created_at) from runs r where r.issue_id = issues.id)
 where exists (select 1 from runs r where r.issue_id = issues.id);
