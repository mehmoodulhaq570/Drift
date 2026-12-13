//! General preferences from `settings.toml` and `drift://settings` (ADR 0013).

use serde::{Deserialize, Serialize};

/// What Drift opens when it starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Startup {
    /// The tabs from last time. The default.
    #[default]
    Restore,
    /// A new-tab page only.
    NewTab,
}

/// Light or dark chrome and pages (`prefers-color-scheme`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Follow the Windows setting. The default.
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    /// Whether to draw dark, given the Windows setting.
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

/// How strictly the engine blocks trackers (ADR 0017). Balanced is the engine's own default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackingPrevention {
    Off,
    /// Only known harmful trackers (cryptomining, fingerprinting).
    Basic,
    /// Also trackers from sites you haven't visited. The default.
    #[default]
    Balanced,
    /// Most trackers; some sites may not work.
    Strict,
}

/// What "Clear browsing data" removes (ADR 0017).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClearData {
    pub history: bool,
    /// Cookies and other site data (storage, service workers).
    pub cookies: bool,
    pub cache: bool,
    /// The downloads list (files stay).
    pub downloads: bool,
}

impl ClearData {
    pub fn is_empty(self) -> bool {
        !(self.history || self.cookies || self.cache || self.downloads)
    }
}

/// The search engine for the address bar and the new-tab page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchProvider {
    #[default]
    Google,
    Bing,
    DuckDuckGo,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_follows_windows_only_when_set_to_system() {
        assert!(Theme::System.is_dark(true));
        assert!(!Theme::System.is_dark(false));
        assert!(Theme::Dark.is_dark(false));
        assert!(!Theme::Light.is_dark(true));
    }
}
