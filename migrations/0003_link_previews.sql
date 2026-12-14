-- Cached OpenGraph thumbnails, one row per link, refreshed only on an explicit
-- user action. Image bytes stay inside linq; nothing is embedded from the
-- third-party origin in the browser.
CREATE TABLE IF NOT EXISTS link_previews (
  link_id UUID PRIMARY KEY REFERENCES item_links(id) ON DELETE CASCADE,
  status TEXT NOT NULL,
  image_url TEXT,
  content_type TEXT,
  image BYTEA,
  fetched_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
