-- The one person who can see a note; null for a note everyone in the workspace shares.
alter table memories add column private_to text references users(id) on delete cascade;
