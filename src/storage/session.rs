//! `%LOCALAPPDATA%\Drift\session.toml`: the open tabs. Written atomically on every change (by the
//! session writer service), so a crash or a kill from Task Manager leaves the last saved session.

use std::{
    io,
    path::{Path, PathBuf},
};

use tracing::{info, warn};

use crate::models::Session;

const HEADER: &str = "# Drift session: the open tabs, restored at startup. Written by Drift.\n\n";

/// The saved session, or `None` if there is none. An unreadable file is kept as `.bad`.
pub fn load(path: &Path) -> Option<Session> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            warn!(error = %e, "couldn't read the session");
            return None;
        }
    };
    match toml::from_str::<Session>(&text) {
        Ok(session) => Some(session),
        Err(e) => {
            warn!(error = %e, "session file is invalid; starting fresh");
            let backup = backup_path(path);
            if std::fs::rename(path, &backup).is_ok() {
                info!(backup = %backup.display(), "kept the invalid session file");
            }
            None
        }
    }
}

/// Writes atomically: a crash mid-write never leaves a half-written file.
pub fn save(path: &Path, session: &Session) -> io::Result<()> {
    let body = toml::to_string_pretty(session).map_err(io::Error::other)?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, format!("{HEADER}{body}"))?;
    std::fs::rename(&tmp, path)
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("toml.bad")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SessionTab;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drift-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = temp_dir("session-roundtrip");
        let path = dir.join("session.toml");
        let session = Session {
            active: 1,
            tabs: vec![
                SessionTab {
                    url: "https://example.com/".into(),
                    title: "Example \"Domain\"".into(),
                    pinned: true,
                    muted: false,
                },
                SessionTab {
                    url: "https://drift.internal/newtab.html".into(),
                    ..SessionTab::default()
                },
            ],
        };
        save(&path, &session).unwrap();
        assert_eq!(load(&path), Some(session));
        assert!(!dir.join("session.toml.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_file_is_no_session() {
        assert_eq!(load(Path::new(r"C:\nonexistent\drift\session.toml")), None);
    }

    #[test]
    fn invalid_file_is_kept_aside() {
        let dir = temp_dir("session-invalid");
        let path = dir.join("session.toml");
        std::fs::write(&path, "tabs = 42").unwrap();
        assert_eq!(load(&path), None);
        assert!(dir.join("session.toml.bad").exists());
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_fields_default() {
        let s: Session = toml::from_str("[[tabs]]\nurl = \"https://a.test/\"").unwrap();
        assert_eq!(s.active, 0);
        assert_eq!(s.tabs[0].title, "");
        assert!(!s.tabs[0].pinned);
    }
}
