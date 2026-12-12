-- Pages the user visited. One row per URL; `visits` keeps every visit for the history page.
CREATE TABLE urls (
  id INTEGER PRIMARY KEY,
  url TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL DEFAULT '',
  visit_count INTEGER NOT NULL DEFAULT 0,
  typed_count INTEGER NOT NULL DEFAULT 0,  -- visits entered in the address bar
  last_visit INTEGER NOT NULL              -- unix ms
);

CREATE TABLE visits (
  id INTEGER PRIMARY KEY,
  url_id INTEGER NOT NULL REFERENCES urls(id) ON DELETE CASCADE,
  visit_time INTEGER NOT NULL,             -- unix ms
  transition INTEGER NOT NULL              -- 0 = link, 1 = typed
);

CREATE INDEX visits_time ON visits(visit_time);
CREATE INDEX visits_url ON visits(url_id);
