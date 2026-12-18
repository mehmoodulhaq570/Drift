use crate::models::{DownloadId, PermissionKind, PermissionState, TabId};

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
    /// A second `drift.exe <arg>` handed its argument over (ADR 0020): a link clicked in another
    /// program, a file, or a search. Opens it in a new active tab; empty = the new-tab page.
    OpenFromOtherProgram(String),
    /// Opens an InPrivate window: another Drift process (ADR 0018).
    NewInPrivateWindow,
    CloseTab(TabId),
    CloseActiveTab,
    /// Closes every other unpinned tab.
    CloseOtherTabs(TabId),
    CloseTabsToTheRight(TabId),
    /// Reopens the most recently closed tab where it was (Ctrl+Shift+T).
    ReopenClosedTab,
    DuplicateTab(TabId),
    ReloadTab(TabId),
    ActivateTab(TabId),
    /// Activates the tab `offset` places away, wrapping (Ctrl+Tab = 1, Ctrl+Shift+Tab = −1).
    CycleTab(isize),
    /// Activates the tab at this index (Ctrl+1…8).
    SelectTab(usize),
    SelectLastTab,
    /// Put a background tab to sleep now (tab menu); never the active tab.
    SleepTab(TabId),
    ToggleMute(TabId),
    TogglePin(TabId),
    /// Drag to reorder: move the tab to this strip index (kept within its pinned/unpinned group).
    MoveTab {
        id: TabId,
        index: usize,
    },
    ToggleFullscreen,
    /// Opens the app menu (⋯).
    OpenMenu,
    /// Shows `drift://history`: switches to a tab already showing it, else opens one (Ctrl+H).
    OpenHistory,
    /// Shows `drift://bookmarks` the same way (Ctrl+Shift+O).
    OpenBookmarks,
    /// Shows `drift://settings` the same way.
    OpenSettings,
    /// Shows `drift://downloads` the same way (Ctrl+J).
    OpenDownloads,
    /// The toolbar's downloads button: shows or hides the downloads flyout.
    ToggleDownloads,
    PauseDownload(DownloadId),
    ResumeDownload(DownloadId),
    CancelDownload(DownloadId),
    /// Keeps a finished dangerous download: it gets its real name (ADR 0016).
    KeepDownload(DownloadId),
    /// Discards a finished dangerous download: its file is deleted.
    DiscardDownload(DownloadId),
    /// Opens a completed download's file (flyout).
    OpenDownload(DownloadId),
    /// Shows a download's file in its folder (flyout).
    ShowDownload(DownloadId),
    /// The star (Ctrl+D): bookmarks the active page on the bookmarks bar, or removes it if it
    /// is bookmarked anywhere.
    ToggleBookmark,
    /// Opens a bookmark from the bar or its menus, in the active tab or a new one next to it.
    OpenBookmark {
        url: String,
        new_tab: bool,
    },
    DeleteBookmark(i64),
    /// Shows or hides the bookmarks bar (Ctrl+Shift+B).
    ToggleBookmarkBar,
    /// Page zoom of the active tab, saved for its site (Ctrl+Plus, Ctrl+Minus, Ctrl+0).
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Opens the find bar on the active page (Ctrl+F).
    Find,
    /// Opens the print preview for the active page (Ctrl+P).
    Print,
    /// The active tab's permission prompt: Allow or Block, saved for the site.
    AnswerPermission {
        allow: bool,
    },
    /// The prompt's close button: denied this time, asked again next time.
    DismissPermission,
    /// Changes a site's stored permission (`None`: the site asks again).
    SetSitePermission {
        origin: String,
        kind: PermissionKind,
        state: Option<PermissionState>,
    },
    /// Forgets every permission of a site.
    ResetSitePermissions(String),
    Quit,
}
