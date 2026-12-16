-- Saved reading list is independent from unread/read and archived state.
ALTER TABLE items ADD COLUMN IF NOT EXISTS is_reading_list BOOLEAN NOT NULL DEFAULT false;
CREATE INDEX IF NOT EXISTS idx_items_reading_list
  ON items(owner_id, updated_at DESC) WHERE is_reading_list AND NOT is_archived;
