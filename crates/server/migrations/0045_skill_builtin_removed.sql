-- No skill is built in any more. The flag marked one row per workspace, the
-- run contract stored as a skill, and the last thing that read it was the
-- clean-up of that row when the workspace had written house rules of its own.
-- That clean-up happens here, while the flag can still say which row it is;
-- a skill a person happened to name `run-contract` is left alone.
delete from agent_skills
 where skill_id in (
    select old.id from skills old
     where old.builtin = 1 and old.name = 'run-contract'
       and exists (select 1 from skills own
                    where own.workspace_id = old.workspace_id and own.name = 'house-rules'));

delete from skills
 where builtin = 1 and name = 'run-contract'
   and exists (select 1 from skills own
                where own.workspace_id = skills.workspace_id and own.name = 'house-rules');

alter table skills drop column builtin;
