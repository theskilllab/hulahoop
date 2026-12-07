-- Lines a run's published head adds and removes against the task's base, as
-- its runner counted them. Null for a run that published no head, and for
-- runs from before the count was kept.
alter table runs add column additions integer;
alter table runs add column deletions integer;
