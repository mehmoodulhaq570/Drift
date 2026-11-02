/// Why a navigation failed, reduced to what the user needs to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavError {
    Offline,
    NameNotResolved,
    CannotConnect,
    Timeout,
    Certificate,
    Other,
}

/// How a navigation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    Success,
    /// Superseded by another navigation or stopped by the user; not an error.
    Cancelled,
    Failed(NavError),
}
