-- A general link between two tasks. `after`: issue_id merges after linked_id.
-- `split_from`: issue_id was split from linked_id. Nothing here is specific to
-- repositories.
create table if not exists issue_links (
    issue_id blob not null references issues(id) on delete cascade,
    linked_id blob not null references issues(id) on delete cascade,
    kind text not null check (kind in ('after', 'split_from')),
    created_at text not null,
    primary key (issue_id, linked_id, kind)
);
create index if not exists issue_links_by_linked on issue_links(linked_id);

-- What choose_repository recorded about other repositories; applied with the
-- repository choice.
alter table run_turn_results add column split text;
