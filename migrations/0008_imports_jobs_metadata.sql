-- Import staging, durable background jobs and metadata columns.
-- Imports are staged for duplicate review before any library writes happen.
CREATE TABLE IF NOT EXISTS imports (
  id UUID PRIMARY KEY,
  owner_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  format TEXT NOT NULL,
  filename TEXT,
  status TEXT NOT NULL CHECK (status IN ('pending_review','processing','completed','failed','cancelled')),
  default_duplicate_action TEXT,
  last_error TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  completed_at TIMESTAMPTZ
);
-- One active import per user, even across multiple app instances.
CREATE UNIQUE INDEX IF NOT EXISTS imports_one_active_per_owner
  ON imports(owner_id) WHERE status IN ('pending_review','processing');
CREATE INDEX IF NOT EXISTS idx_imports_owner_created
  ON imports(owner_id, created_at DESC);

CREATE TABLE IF NOT EXISTS import_rows (
  id UUID PRIMARY KEY,
  import_id UUID NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
  row_number INTEGER NOT NULL,
  title TEXT NOT NULL,
  url TEXT NOT NULL DEFAULT '',
  raw_url TEXT,
  description TEXT,
  folder_path TEXT NOT NULL DEFAULT '',
  icon TEXT,
  color TEXT,
  item_type TEXT,
  tags TEXT[] NOT NULL DEFAULT '{}',
  links JSONB NOT NULL DEFAULT '[]'::jsonb,
  added_at TIMESTAMPTZ,
  modified_at TIMESTAMPTZ,
  is_unread BOOLEAN NOT NULL DEFAULT false,
  is_archived BOOLEAN NOT NULL DEFAULT false,
  is_favorite BOOLEAN NOT NULL DEFAULT false,
  is_reading_list BOOLEAN NOT NULL DEFAULT false,
  duplicate_kind TEXT,
  duplicate_item_id UUID,
  duplicate_link_id UUID,
  duplicate_row_id UUID,
  duplicate_title TEXT,
  action TEXT,
  status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','imported','skipped','replaced','merged','error')),
  item_id UUID,
  error TEXT,
  processed_at TIMESTAMPTZ,
  UNIQUE(import_id, row_number)
);
CREATE INDEX IF NOT EXISTS idx_import_rows_import
  ON import_rows(import_id, row_number);

-- Durable Postgres-backed job queue. Multiple app instances claim work with
-- SKIP LOCKED; partial unique dedupe_key prevents duplicate queued work.
CREATE TABLE IF NOT EXISTS jobs (
  id UUID PRIMARY KEY,
  kind TEXT NOT NULL,
  payload JSONB NOT NULL,
  owner_id UUID REFERENCES users(id) ON DELETE CASCADE,
  dedupe_key TEXT,
  status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','running','done','failed')),
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 4,
  run_after TIMESTAMPTZ NOT NULL DEFAULT now(),
  locked_at TIMESTAMPTZ,
  locked_by TEXT,
  last_error TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS jobs_active_dedupe
  ON jobs(dedupe_key)
  WHERE dedupe_key IS NOT NULL AND status IN ('queued','running');
CREATE INDEX IF NOT EXISTS idx_jobs_claim
  ON jobs(kind, status, run_after, created_at);

-- Background metadata fetch results cached with the preview. Favicon bytes are
-- served by linq itself, never hot-linked from the origin.
ALTER TABLE link_previews ADD COLUMN IF NOT EXISTS favicon BYTEA;
ALTER TABLE link_previews ADD COLUMN IF NOT EXISTS favicon_content_type TEXT;
ALTER TABLE link_previews ADD COLUMN IF NOT EXISTS site_name TEXT;
ALTER TABLE link_previews ADD COLUMN IF NOT EXISTS description TEXT;
