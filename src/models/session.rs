use serde::{Deserialize, Serialize};

/// The open tabs, saved on every change and restored at startup (also after a crash).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// Index into `tabs` of the tab that was active.
    pub active: usize,
    pub tabs: Vec<SessionTab>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionTab {
    pub url: String,
    /// Shown in the tab strip until the restored tab loads.
    pub title: String,
    pub pinned: bool,
    pub muted: bool,
}
