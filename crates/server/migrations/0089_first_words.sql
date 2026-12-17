-- A run a person's comment started (`reply_to_comment_id`) sends the agent's
-- first words, stored as a comment that replies to that one
-- (`replies_to_comment_id`).
alter table runs add column reply_to_comment_id blob references comments(id) on delete set null;
alter table comments add column replies_to_comment_id blob references comments(id) on delete set null;
