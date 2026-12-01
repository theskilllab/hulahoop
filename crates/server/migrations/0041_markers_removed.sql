-- The text markers are gone: a turn ends through Hulahoop's tools. Saved
-- notes that tell agents how to write a marker are archived (kept, not
-- deleted), and the one seeded skill phrase that named them is reworded.
update memories set archived_at = strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now')
 where archived_at is null
   and (title like '%HULAHOOP_VERDICT%' or body like '%HULAHOOP_VERDICT%'
     or title like '%HULAHOOP_QUESTION%' or body like '%HULAHOOP_QUESTION%'
     or title like '%HULAHOOP_COMMIT%' or body like '%HULAHOOP_COMMIT%'
     or title like '%HULAHOOP_MEMORY%' or body like '%HULAHOOP_MEMORY%');

update skills set source = replace(source,
  'the final verdict or question marker', 'how the turn ends')
 where source like '%the final verdict or question marker%';
