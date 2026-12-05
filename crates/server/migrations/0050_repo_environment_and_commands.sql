-- How a run gets a repository's tools, and the commands it runs there.
-- `environment` null means not recorded yet; `commands_recorded_at` null means
-- the commands never were, so an empty command can mean "none".
alter table repos add column environment text;
alter table repos add column setup_command text not null default '';
alter table repos add column format_command text not null default '';
alter table repos add column command_files text not null default '';
alter table repos add column commands_recorded_at text;
-- Every repository added so far was run through its flake.
update repos set environment = 'flake';
