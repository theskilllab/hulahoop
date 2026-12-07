-- `split_from` becomes `part_of`: issue_id is a sub-task of linked_id, at most
-- one parent per task, with a position for the order of a parent's sub-tasks.
-- `after` rows have no position. SQLite cannot alter a check constraint, so the
-- table is rebuilt; `issue_id` keeps its name because change announcements
-- read it.
create table issue_links_rebuilt (
    issue_id blob not null references issues(id) on delete cascade,
    linked_id blob not null references issues(id) on delete cascade,
    kind text not null check (kind in ('after', 'part_of')),
    position integer,
    created_at text not null,
    primary key (issue_id, linked_id, kind),
    check ((kind = 'part_of') = (position is not null))
);
insert into issue_links_rebuilt (issue_id, linked_id, kind, position, created_at)
select issue_id, linked_id,
       case kind when 'split_from' then 'part_of' else kind end,
       case kind when 'split_from'
            then row_number() over (partition by linked_id, kind order by created_at, issue_id) - 1
       end,
       created_at
  from issue_links;
drop table issue_links;
alter table issue_links_rebuilt rename to issue_links;
create index issue_links_by_linked on issue_links(linked_id);
create unique index issue_links_one_parent on issue_links(issue_id) where kind = 'part_of';
