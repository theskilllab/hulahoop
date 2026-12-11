-- A merge moves a base branch, so the other open pull requests' conflict
-- answers go stale until GitHub has worked them out again. `since` is when
-- that check was opened (null: none is waited on); `asks` counts the extra
-- reads GitHub answered with "still computing".
alter table pull_requests add column conflict_check_since text;
alter table pull_requests add column conflict_check_asks integer not null default 0;
