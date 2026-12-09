-- When a person's typed answer to a split question was read as neither yes
-- nor no: they are told so once per proposal.
alter table split_proposals add column unclear_at text;
-- When a person rejected the proposal, as against it being replaced or set
-- aside: the same split is not proposed again after a rejection.
alter table split_proposals add column rejected_at text;
