-- On a reply row: Lumi's quick replies and what it chose not to do, as JSON
-- text, null when there are none.
alter table lumi_messages add column chips text;
alter table lumi_messages add column skipped text;
