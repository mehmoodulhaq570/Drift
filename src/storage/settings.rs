//! `%LOCALAPPDATA%\Drift\settings.toml`: user preferences, changed on `drift://settings` or by hand
//! while Drift is closed. Missing keys fall back to defaults; an unreadable file is kept as `.bad`
//! and replaced.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::models::{ResourcePreferences, SearchProvider, Startup, Theme, TrackingPrevention};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Plain values come before the tables: TOML can't put them after one.
    pub startup: Startup,
    pub theme: Theme,
    pub search_engine: SearchProvider,
    pub show_bookmark_bar: bool,
    /// Each download asks where to save it (ADR 0016).
    pub ask_where_to_save: bool,
    /// How strictly trackers are blocked (ADR 0017).
    pub tracking_prevention: TrackingPrevention,
    /// Where downloads are saved; not set means the Windows Downloads folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_folder: Option<PathBuf>,
    pub resource_preferences: ResourcePreferences,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            startup: Startup::default(),
            theme: Theme::default(),
            search_engine: SearchProvider::default(),
            show_bookmark_bar: true,
            ask_where_to_save: false,
            tracking_prevention: TrackingPrevention::default(),
            download_folder: None,
            resource_preferences: ResourcePreferences::default(),
        }
    }
}

const HEADER: &str = "\
# Drift settings, also on drift://settings. Edit while Drift is closed: Drift writes this file when a
# setting changes.
#
# startup = \"restore\" (default) | \"new_tab\"
# theme = \"system\" (default) | \"light\" | \"dark\"
# search_engine = \"google\" (default) | \"bing\" | \"duck_duck_go\"
# show_bookmark_bar = true | false   (Ctrl+Shift+B)
# ask_where_to_save = true | false (default)   (each download opens the Save dialog)
# tracking_prevention = \"off\" | \"basic\" | \"balanced\" (default) | \"strict\"
# download_folder = 'D:\\Downloads'  (not set: the Windows Downloads folder)
#
# [resource_preferences]
# mode = \"performance\" | \"balanced\" (default) | \"memory_saver\"
#   performance  - keep background tabs running longer; discard only as a last resort
#   balanced     - adapt to system memory pressure
#   memory_saver - put inactive tabs to sleep sooner
# never_sleep_sites = [\"youtube.com\", \"music.example.com\"]
#   tabs on these sites (and their subdomains) are never put to sleep or discarded

";

pub fn parse(text: &str) -> Result<Settings, toml::de::Error> {
    toml::from_str(text)
}

/// Loads settings, creating the file with defaults on first run.
pub fn load_or_create(path: &Path) -> Settings {
    match std::fs::read_to_string(path) {
        Ok(text) => match parse(&text) {
            Ok(settings) => settings,
            Err(e) => {
                warn!(error = %e, path = %path.display(), "settings file is invalid; using defaults");
                let backup = backup_path(path);
                if std::fs::rename(path, &backup).is_ok() {
                    info!(backup = %backup.display(), "kept the invalid settings file");
                }
                create_default(path)
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => create_default(path),
        Err(e) => {
            warn!(error = %e, "couldn't read settings; using defaults");
            Settings::default()
        }
    }
}

fn create_default(path: &Path) -> Settings {
    let settings = Settings::default();
    if let Err(e) = save(path, &settings) {
        warn!(error = %e, "couldn't write default settings");
    }
    settings
}

/// Writes atomically: a crash mid-write never leaves a half-written file.
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    let body = toml::to_string_pretty(settings).map_err(io::Error::other)?;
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
    use crate::models::ResourceMode;

    #[test]
    fn empty_file_means_defaults_with_balanced() {
        let s = parse("").unwrap();
        assert_eq!(s, Settings::default());
        assert_eq!(s.resource_preferences.mode, ResourceMode::Balanced);
        assert!(s.show_bookmark_bar);
    }

    #[test]
    fn reads_the_documented_format() {
        let s = parse(
            r#"
            [resource_preferences]
            mode = "memory_saver"
            protect_pinned_tabs = false
            "#,
        )
        .unwrap();
        assert_eq!(s.resource_preferences.mode, ResourceMode::MemorySaver);
        assert!(!s.resource_preferences.protect_pinned_tabs);
        // Unspecified keys keep their defaults.
        assert!(s.resource_preferences.automatic_tab_suspension);
        assert!(s.resource_preferences.protect_audio_tabs);
    }

    #[test]
    fn reads_general_settings_and_old_files_without_them() {
        let s =
            parse("startup = \"new_tab\"\ntheme = \"dark\"\nsearch_engine = \"duck_duck_go\"\n")
                .unwrap();
        assert_eq!(s.startup, Startup::NewTab);
        assert_eq!(s.theme, Theme::Dark);
        assert_eq!(s.search_engine, SearchProvider::DuckDuckGo);
        let old = parse("show_bookmark_bar = false").unwrap();
        assert_eq!(
            (old.startup, old.theme, old.search_engine),
            (Startup::Restore, Theme::System, SearchProvider::Google)
        );
        assert!(parse("theme = \"pink\"").is_err());
    }

    #[test]
    fn reads_never_sleep_sites_and_old_files_without_them() {
        let s = parse(
            r#"
            [resource_preferences]
            never_sleep_sites = ["youtube.com", "*.example.org"]
            "#,
        )
        .unwrap();
        assert_eq!(
            s.resource_preferences.never_sleep_sites,
            vec!["youtube.com".to_owned(), "*.example.org".to_owned()]
        );
        let old = parse("[resource_preferences]\nmode = \"balanced\"").unwrap();
        assert!(old.resource_preferences.never_sleep_sites.is_empty());
    }

    #[test]
    fn unknown_mode_is_an_error() {
        assert!(parse("[resource_preferences]\nmode = \"turbo\"").is_err());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = std::env::temp_dir().join(format!("drift-settings-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        let mut s = Settings::default();
        s.resource_preferences.mode = ResourceMode::Performance;
        s.show_bookmark_bar = false;
        save(&path, &s).unwrap();
        assert_eq!(load_or_create(&path), s);
        s.download_folder = Some(PathBuf::from(r"D:\Downloads\ünï"));
        save(&path, &s).unwrap();
        assert_eq!(load_or_create(&path), s);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# Drift settings"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
