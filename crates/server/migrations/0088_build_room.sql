-- A run started light: it reserves `allowance_bytes` until it asks for build
-- room (`room_asked_at`) and the claim grants it (`room_granted_at`,
-- `room_memory_bytes`). Null `allowance_bytes` is a run that started with
-- its whole predicted need.
alter table runs add column allowance_bytes integer;
alter table runs add column room_asked_at text;
alter table runs add column room_granted_at text;
alter table runs add column room_memory_bytes integer;
