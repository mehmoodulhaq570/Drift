-- Dangerous downloads (ADR 0016): saved under a temporary `path` until kept; `keep_as` is where the
-- file goes then. NULL for every other download.
ALTER TABLE downloads ADD COLUMN keep_as TEXT;
