-- One line that tells agents what a repository is for. NULL means never seeded
-- and never edited; a seed or a person's edit sets it.
alter table repos add column description text;
