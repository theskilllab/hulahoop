-- A file lives in artifact_files only. Any row that still holds its one file
-- on itself is copied over first, with the artifact's id as 0030 did.
insert into artifact_files (id, artifact_id, filename, mime, size, sha256, created_at)
select id, id, filename, mime, size, sha256, created_at from artifacts
 where filename <> ''
   and not exists (select 1 from artifact_files where artifact_files.artifact_id = artifacts.id);

alter table artifacts drop column filename;
alter table artifacts drop column mime;
alter table artifacts drop column size;
alter table artifacts drop column sha256;
alter table artifacts drop column kind;
