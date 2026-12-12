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

/// How a navigation began, for history. Typed visits rank higher in address bar suggestions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisitSource {
    /// Entered in the address bar.
    Typed,
    /// A link, a redirect, back/forward or the page itself.
    Link,
    /// The page coming back: a reload, a restored session tab or a discarded tab waking up.
    /// Not a new visit, so it isn't recorded.
    Reload,
}
