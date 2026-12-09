-- When GitHub answered the repair at start about a Done task's pull request,
-- merged or not, so the repair never asks about that task again.
alter table issues add column merge_checked_at text;
