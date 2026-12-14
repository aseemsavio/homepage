-- Autocomplete answers from SQL with one query per request. Trigram indexes let
-- the substring/ILIKE match stay index-backed on tags and folders, matching the
-- indexes that already exist for item titles and link urls/tags.
CREATE INDEX IF NOT EXISTS trg_tags_name ON tags USING gin (name gin_trgm_ops);
CREATE INDEX IF NOT EXISTS trg_folders_name ON folders USING gin (name gin_trgm_ops);
