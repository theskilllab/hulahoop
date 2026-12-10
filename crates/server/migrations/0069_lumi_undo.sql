-- The inverse person tool call of a change, as JSON {"tool", "arguments"},
-- and when a person ran it.
alter table mcp_calls add column undo text;
alter table mcp_calls add column undone_at text;
