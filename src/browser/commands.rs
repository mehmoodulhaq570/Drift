/// Every user intent becomes a `Command`; the app executes it against state and the engine.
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
}
