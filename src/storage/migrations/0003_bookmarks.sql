-- Bookmarks: a tree of folders and pages. Two fixed roots that can't be moved, renamed or deleted:
-- 1 = the bookmarks bar, 2 = other bookmarks. Positions are 0..n-1 within each folder.
CREATE TABLE bookmarks (
  id INTEGER PRIMARY KEY,
  parent_id INTEGER REFERENCES bookmarks(id) ON DELETE CASCADE,
  kind INTEGER NOT NULL,                   -- 0 = folder, 1 = page
  title TEXT NOT NULL,
  url TEXT,
  position INTEGER NOT NULL,
  created INTEGER NOT NULL,                -- unix ms
  CHECK ((kind = 0 AND url IS NULL) OR (kind = 1 AND url IS NOT NULL))
);
CREATE INDEX bookmarks_parent ON bookmarks(parent_id, position);
CREATE INDEX bookmarks_url ON bookmarks(url);

INSERT INTO bookmarks (id, parent_id, kind, title, url, position, created) VALUES
  (1, NULL, 0, 'Bookmarks bar', NULL, 0, 0),
  (2, NULL, 0, 'Other bookmarks', NULL, 1, 0);
