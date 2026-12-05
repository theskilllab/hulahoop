-- The question or blocked reason a person's comment answers, written when the
-- answer resumes the task, so the pair survives later comments.
alter table comments add column answers_comment_id blob references comments(id) on delete set null;

-- Answers stored before the link existed are found by the exact prefix the
-- server writes, `Answer to "<question>":` and a blank line (11 + 2 + 2
-- characters around the question). Anything else stays unlinked.
update comments set answers_comment_id = (
    select q.id from comments q
     where q.issue_id = comments.issue_id
       and q.pinned = 1
       and q.rowid <> comments.rowid
       and q.created_at <= comments.created_at
       and substr(comments.body, 1, length(q.body) + 15)
           = 'Answer to "' || q.body || '":' || char(10) || char(10)
     order by q.created_at desc, q.rowid desc limit 1)
 where author_type = 'human' and body like 'Answer to "%';
