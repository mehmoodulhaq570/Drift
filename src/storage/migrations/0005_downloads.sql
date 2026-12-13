-- Downloads (ADR 0014). `run` is the Drift process that started the download and `key` the
-- engine's number for it in that run: updates find the row by both.
CREATE TABLE downloads (
  id INTEGER PRIMARY KEY,
  run INTEGER NOT NULL,
  key INTEGER NOT NULL,
  url TEXT NOT NULL,
  path TEXT NOT NULL,
  mime TEXT NOT NULL DEFAULT '',
  total_bytes INTEGER,
  received_bytes INTEGER NOT NULL DEFAULT 0,
  state INTEGER NOT NULL,       -- 0 running, 1 paused, 2 failed, 3 completed, 4 cancelled
  error INTEGER,                -- DownloadError code when failed
  started INTEGER NOT NULL,     -- unix ms
  ended INTEGER,
  UNIQUE (run, key)
);
CREATE INDEX downloads_started ON downloads(started);
