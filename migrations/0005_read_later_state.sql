-- Read-later state: existing items stay read and not archived; new items default unread.
ALTER TABLE items ADD COLUMN IF NOT EXISTS is_unread BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE items ADD COLUMN IF NOT EXISTS is_archived BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE items ALTER COLUMN is_unread SET DEFAULT true;
ALTER TABLE users ADD COLUMN IF NOT EXISTS mark_read_on_open BOOLEAN NOT NULL DEFAULT false;
CREATE INDEX IF NOT EXISTS idx_items_unread ON items(owner_id, updated_at DESC) WHERE is_unread AND NOT is_archived;
CREATE INDEX IF NOT EXISTS idx_items_archived ON items(owner_id, updated_at DESC) WHERE is_archived;
