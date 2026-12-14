-- A release made in Hulahoop: one milestone, one repository, and the commit
-- its target meant when it was last saved. It is a draft while published_at
-- is null. Its tasks are derived from the stored base line; only the tasks a
-- person left out of the notes are stored. The publish columns are written
-- by publishing, never by a draft's save.
create table releases (
    id blob primary key,
    workspace_id blob not null,
    milestone_id blob not null references milestones(id),
    repo_id blob not null references repos(id) on delete cascade,
    version text not null,
    name text,
    target text not null,
    target_commit text not null,
    -- Null until a person edits the notes; a stored text is never regenerated.
    notes text,
    prerelease integer not null,
    created_by blob,
    created_at text not null,
    updated_at text not null,
    -- Set before GitHub is asked to publish; cleared when GitHub refuses.
    publish_started_at text,
    publish_error text,
    published_at text,
    published_by blob,
    github_release_id integer,
    github_url text
);
create unique index releases_one_version on releases (repo_id, version);
create index releases_by_milestone on releases (milestone_id, created_at);

create table release_left_out (
    release_id blob not null references releases(id) on delete cascade,
    issue_id blob not null,
    primary key (release_id, issue_id)
);
