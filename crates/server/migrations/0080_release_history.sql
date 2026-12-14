-- A repository's base line and tags, as the last fetch reported them. The
-- server never reads the mirror itself; releases are worked out from these
-- on read. Position 1 is the root commit of the base's first-parent line.
create table repo_commits (
    repo_id text not null references repos(id) on delete cascade,
    position integer not null,
    revision text not null,
    primary key (repo_id, position)
);
create unique index repo_commits_revision on repo_commits (repo_id, revision);

-- Every tag in the mirror, peeled to its commit. Which of them are releases
-- is decided on read.
create table repo_tags (
    repo_id text not null references repos(id) on delete cascade,
    name text not null,
    revision text not null,
    tagged_at text,
    primary key (repo_id, name)
);
