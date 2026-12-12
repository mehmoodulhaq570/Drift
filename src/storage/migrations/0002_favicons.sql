-- One icon per site (host), shown on the history page. Small PNGs only (the dispatcher caps the size).
CREATE TABLE favicons (
  host TEXT PRIMARY KEY,
  png BLOB NOT NULL,
  updated INTEGER NOT NULL                 -- unix ms; icons not seen for 90 days are removed
);
