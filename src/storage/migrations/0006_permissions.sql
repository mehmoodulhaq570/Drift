-- Site permissions the user answered (ADR 0015). A site without a row has to ask.
-- `kind` and `state` are PermissionKind / PermissionState keys; `changed` is Unix milliseconds.
CREATE TABLE site_permissions (
  origin TEXT NOT NULL,
  kind TEXT NOT NULL,
  state TEXT NOT NULL,
  changed INTEGER NOT NULL,
  PRIMARY KEY (origin, kind)
) WITHOUT ROWID;
