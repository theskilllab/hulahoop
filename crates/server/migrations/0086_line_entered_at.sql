-- A piece of work's place in the queue's line, on its head: the parent, or
-- the task with no parent. Pieces that ran before this column existed take
-- the earliest run among the head's and its sub-tasks'; a task in Backlog
-- has left the line and gets none.
alter table issues add column line_entered_at text;
update issues set line_entered_at =
       (select min(r.created_at) from runs r
         where r.issue_id = issues.id
            or r.issue_id in (select l.issue_id from issue_links l
                               where l.linked_id = issues.id and l.kind = 'part_of'))
 where status != 'backlog'
   and not exists (select 1 from issue_links l where l.issue_id = issues.id and l.kind = 'part_of');
