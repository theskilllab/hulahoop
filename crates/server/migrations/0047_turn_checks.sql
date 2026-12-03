-- The checklist items a turn ticked through `check_item`, as JSON: which list,
-- the item's text, and whether it is done. Applied to the document when the
-- turn ends with a verdict, and kept as the record of which run ticked what.
alter table run_turn_results add column checks text;
