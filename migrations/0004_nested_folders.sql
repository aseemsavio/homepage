-- Nested folders: parent_id tree, pinning, per-parent sibling ordering.
-- Existing folders stay at the root (parent_id NULL) and keep their ids/items.
ALTER TABLE folders ADD COLUMN IF NOT EXISTS parent_id UUID REFERENCES folders(id) ON DELETE RESTRICT;
ALTER TABLE folders ADD COLUMN IF NOT EXISTS is_pinned BOOLEAN NOT NULL DEFAULT false;

-- Name uniqueness is now per parent, not per owner. NULLS NOT DISTINCT makes
-- root folders share one uniqueness scope.
ALTER TABLE folders DROP CONSTRAINT IF EXISTS folders_owner_id_name_key;
CREATE UNIQUE INDEX IF NOT EXISTS folders_owner_parent_name
  ON folders(owner_id, parent_id, name) NULLS NOT DISTINCT;
CREATE INDEX IF NOT EXISTS idx_folders_tree
  ON folders(owner_id, parent_id, sort_order);
