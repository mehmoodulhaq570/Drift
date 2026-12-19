use std::{io, path::PathBuf};

/// Where Drift keeps its data: `%LOCALAPPDATA%\Drift`.
#[derive(Clone, Debug)]
pub struct DriftPaths {
    /// WebView2 user data folder (cookies, cache, site storage).
    pub user_data: PathBuf,
    pub logs: PathBuf,
    pub settings: PathBuf,
    /// The open tabs, restored at startup.
    pub session: PathBuf,
    /// SQLite database: history, bookmarks, downloads, permissions, zoom levels.
    pub db: PathBuf,
    /// Run markers and crash dumps (ADR 0019).
    pub crashes: PathBuf,
    /// Drift's internal pages (new-tab page), served to web views from a virtual host.
    pub pages: PathBuf,
    /// `%LOCALAPPDATA%` itself: Chrome and Edge keep their profiles there (bookmark import).
    pub local_app_data: PathBuf,
    /// An InPrivate window (ADR 0018): browsing data stays in memory. Its internal pages have
    /// their own folder, so its new-tab page doesn't replace the normal one.
    pub in_private: bool,
}

impl DriftPaths {
    pub fn from_env() -> Self {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        Self::under(base.join("Drift"))
    }

    fn under(root: PathBuf) -> Self {
        let local_app_data = root
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| root.clone());
        Self {
            user_data: root.join("User Data"),
            logs: root.join("logs"),
            settings: root.join("settings.toml"),
            session: root.join("session.toml"),
            db: root.join("drift.db"),
            crashes: root.join("crashes"),
            pages: root.join("pages"),
            local_app_data,
            in_private: false,
        }
    }

    /// The same places for an InPrivate window.
    pub fn in_private(mut self) -> Self {
        self.pages = self.pages.with_file_name("inprivate-pages");
        self.in_private = true;
        self
    }

    pub fn create_dirs(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.user_data)?;
        std::fs::create_dir_all(&self.logs)?;
        std::fs::create_dir_all(&self.crashes)?;
        std::fs::create_dir_all(&self.pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_under_root() {
        let p = DriftPaths::under(PathBuf::from(r"C:\Data\Drift"));
        assert_eq!(p.user_data, PathBuf::from(r"C:\Data\Drift\User Data"));
        assert_eq!(p.logs, PathBuf::from(r"C:\Data\Drift\logs"));
        assert_eq!(p.settings, PathBuf::from(r"C:\Data\Drift\settings.toml"));
        assert_eq!(p.pages, PathBuf::from(r"C:\Data\Drift\pages"));
        assert_eq!(p.session, PathBuf::from(r"C:\Data\Drift\session.toml"));
        assert_eq!(p.local_app_data, PathBuf::from(r"C:\Data"));
        let private = p.in_private();
        assert!(private.in_private);
        assert_eq!(
            private.pages,
            PathBuf::from(r"C:\Data\Drift\inprivate-pages")
        );
        assert_eq!(private.db, PathBuf::from(r"C:\Data\Drift\drift.db"));
    }
}
