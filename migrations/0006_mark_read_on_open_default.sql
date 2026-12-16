-- Read-on-open is on by default; users can still turn it off in settings.
ALTER TABLE users ALTER COLUMN mark_read_on_open SET DEFAULT true;
UPDATE users SET mark_read_on_open = true WHERE mark_read_on_open = false;
