-- Page zoom per site (host), in percent. Sites at 100 % have no row.
CREATE TABLE zoom_levels (
  host TEXT PRIMARY KEY,
  percent INTEGER NOT NULL
) WITHOUT ROWID;
