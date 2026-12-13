//! Page zoom per site in `drift.db`. Runs on the service worker thread; the UI thread keeps its
//! own copy, loaded once at startup and changed as the user zooms.

use rusqlite::{Connection, params};

use crate::models::zoom::DEFAULT_PERCENT;

/// Every site with a zoom other than 100 %.
pub fn load(conn: &Connection) -> rusqlite::Result<Vec<(String, u16)>> {
    let mut stmt = conn.prepare_cached("SELECT host, percent FROM zoom_levels")?;
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
}

/// Remembers `percent` for `host`; 100 % forgets it.
pub fn set(conn: &Connection, host: &str, percent: u16) -> rusqlite::Result<()> {
    if percent == DEFAULT_PERCENT {
        conn.execute("DELETE FROM zoom_levels WHERE host = ?1", [host])?;
    } else {
        conn.execute(
            "INSERT INTO zoom_levels (host, percent) VALUES (?1, ?2)
             ON CONFLICT (host) DO UPDATE SET percent = excluded.percent",
            params![host, percent],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db;

    #[test]
    fn levels_are_stored_updated_and_forgotten_at_100() {
        let conn = db::open_in_memory();
        set(&conn, "a.test", 125).unwrap();
        set(&conn, "b.test", 80).unwrap();
        set(&conn, "a.test", 150).unwrap();
        let mut levels = load(&conn).unwrap();
        levels.sort();
        assert_eq!(
            levels,
            vec![("a.test".to_owned(), 150), ("b.test".to_owned(), 80)]
        );
        set(&conn, "a.test", 100).unwrap();
        assert_eq!(load(&conn).unwrap(), vec![("b.test".to_owned(), 80)]);
    }
}
