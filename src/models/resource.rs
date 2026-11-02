use serde::{Deserialize, Serialize};

/// How aggressively Drift trades background-tab responsiveness for memory (ADR 0005).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceMode {
    /// Keep background tabs running longer; suspend late, discard only as a last resort.
    Performance,
    /// Adapt to system memory pressure. The default.
    #[default]
    Balanced,
    /// Put inactive tabs to sleep sooner and discard more readily under pressure.
    MemorySaver,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourcePreferences {
    pub mode: ResourceMode,
    /// Master switch for automatic Suspend/Discard. Off still allows the free
    /// low-memory hint, which has no visible effect.
    pub automatic_tab_suspension: bool,
    pub protect_pinned_tabs: bool,
    pub protect_audio_tabs: bool,
}

impl Default for ResourcePreferences {
    fn default() -> Self {
        Self {
            mode: ResourceMode::Balanced,
            automatic_tab_suspension: true,
            protect_pinned_tabs: true,
            protect_audio_tabs: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balanced_is_the_default() {
        assert_eq!(ResourceMode::default(), ResourceMode::Balanced);
        assert_eq!(ResourcePreferences::default().mode, ResourceMode::Balanced);
    }
}
