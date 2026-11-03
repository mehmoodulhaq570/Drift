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
    /// Opens a blank tab at the end of the strip and activates it.
    NewTab,
    CloseTab(TabId),
    ActivateTab(TabId),
}
