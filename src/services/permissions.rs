//! Site permissions in `drift.db` (ADR 0015). Runs on the service worker thread; the UI thread
//! keeps its own copy, loaded once at startup and changed as the user answers.

use rusqlite::{Connection, params};
use tracing::warn;

use crate::models::{PermissionKind, PermissionState};

/// One stored answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SitePermission {
    pub origin: String,
    pub kind: PermissionKind,
    pub state: PermissionState,
}

/// Every stored answer. Rows this version doesn't know are skipped.
pub fn load(conn: &Connection) -> rusqlite::Result<Vec<SitePermission>> {
    let mut stmt = conn
        .prepare_cached("SELECT origin, kind, state FROM site_permissions ORDER BY origin, kind")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (origin, kind, state) = row?;
        match (
            PermissionKind::from_key(&kind),
            PermissionState::from_key(&state),
        ) {
            (Some(kind), Some(state)) => out.push(SitePermission {
                origin,
                kind,
                state,
            }),
            _ => warn!(kind, state, "skipping an unknown site permission"),
        }
    }
    Ok(out)
}

/// Stores the answer for `origin`; `None` forgets it (the site asks again).
pub fn set(
    conn: &Connection,
    origin: &str,
    kind: PermissionKind,
    state: Option<PermissionState>,
    now: i64,
) -> rusqlite::Result<()> {
    match state {
        None => conn.execute(
            "DELETE FROM site_permissions WHERE origin = ?1 AND kind = ?2",
            params![origin, kind.key()],
        )?,
        Some(state) => conn.execute(
            "INSERT INTO site_permissions (origin, kind, state, changed) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (origin, kind) DO UPDATE SET state = excluded.state,
               changed = excluded.changed",
            params![origin, kind.key(), state.key(), now],
        )?,
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db;

    #[test]
    fn answers_are_stored_changed_and_forgotten() {
        let conn = db::open_in_memory();
        let a = "https://a.test";
        set(
            &conn,
            a,
            PermissionKind::Camera,
            Some(PermissionState::Allow),
            1,
        )
        .unwrap();
        set(
            &conn,
            a,
            PermissionKind::Location,
            Some(PermissionState::Block),
            2,
        )
        .unwrap();
        set(
            &conn,
            a,
            PermissionKind::Camera,
            Some(PermissionState::Block),
            3,
        )
        .unwrap();
        conn.execute(
            "INSERT INTO site_permissions VALUES ('https://b.test', 'teleport', 'allow', 4)",
            [],
        )
        .unwrap();
        let rows = load(&conn).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, PermissionKind::Camera);
        assert_eq!(rows[0].state, PermissionState::Block);
        assert_eq!(rows[1].kind, PermissionKind::Location);
        set(&conn, a, PermissionKind::Camera, None, 5).unwrap();
        let rows = load(&conn).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, PermissionKind::Location);
    }
}
