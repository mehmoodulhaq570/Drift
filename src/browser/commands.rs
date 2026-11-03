use crate::models::TabId;

/// Every user intent becomes a `Command`; the app executes it against state and the engine.
/// Navigation commands apply to the active tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Raw address-bar text: a URL or a search query.
    Navigate(String),
    Back,
    Forward,
    Reload {
        bypass_cache: bool,
    },
    Stop,
    FocusAddressBar,
    /// Opens the new-tab page at the end of the strip and activates it.
    NewTab,
    CloseTab(TabId),
    CloseActiveTab,
    ActivateTab(TabId),
    /// Activates the tab `offset` places away, wrapping (Ctrl+Tab = 1, Ctrl+Shift+Tab = −1).
    CycleTab(isize),
    /// Activates the tab at this index (Ctrl+1…8).
    SelectTab(usize),
    SelectLastTab,
    ToggleFullscreen,
    /// Opens the app menu (⋯).
    OpenMenu,
    Quit,
}
