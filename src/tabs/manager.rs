//! Tab records: create, close, switch. Pure — the app turns the results into engine calls.
//! A record exists whether or not its tab has a live view (CLAUDE.md: tab record ≠ live view).

use std::{collections::VecDeque, rc::Rc, time::Instant};

use super::lifecycle::Lifecycle;
use crate::models::{TabId, VisitSource, zoom::DEFAULT_PERCENT};

/// Host Drift's internal pages are served from (a virtual host mapped to a local folder).
pub const INTERNAL_HOST: &str = "drift.internal";
/// The local new-tab page.
pub const NEW_TAB_URL: &str = "https://drift.internal/newtab.html";
/// The performance page: tab states, process-group memory and memory pressure.
pub const PERFORMANCE_URL: &str = "https://drift.internal/performance.html";
/// The history page: visits by day, search and delete.
pub const HISTORY_URL: &str = "https://drift.internal/history.html";
/// The bookmarks manager: folders, search, edit, move and delete.
pub const BOOKMARKS_URL: &str = "https://drift.internal/bookmarks.html";
/// Downloads: this run's and earlier ones, with their controls.
pub const DOWNLOADS_URL: &str = "https://drift.internal/downloads.html";
/// Settings: startup, appearance, search engine and memory.
pub const SETTINGS_URL: &str = "https://drift.internal/settings.html";
/// Shown once, on the first start: theme, search engine, importing bookmarks (ADR 0021).
pub const WELCOME_URL: &str = "https://drift.internal/welcome.html";

/// Drift's internal pages: the `drift://` name the user types and sees, and the URL served.
const INTERNAL_PAGES: [(&str, &str); 7] = [
    ("drift://newtab", NEW_TAB_URL),
    ("drift://performance", PERFORMANCE_URL),
    ("drift://history", HISTORY_URL),
    ("drift://bookmarks", BOOKMARKS_URL),
    ("drift://settings", SETTINGS_URL),
    ("drift://downloads", DOWNLOADS_URL),
    ("drift://welcome", WELCOME_URL),
];

/// The served URL for a `drift://` name (case-insensitive, trailing `/` allowed).
pub fn internal_page_url(name: &str) -> Option<&'static str> {
    let name = name.trim_end_matches('/');
    INTERNAL_PAGES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(name))
        .map(|(_, url)| *url)
}

/// The `drift://` name of an internal page's URL.
fn internal_page_name(url: &str) -> Option<&'static str> {
    INTERNAL_PAGES
        .iter()
        .find(|(_, page)| *page == url)
        .map(|(alias, _)| *alias)
}
const NEW_TAB_TITLE: &str = "New Tab";
/// How many closed tabs Ctrl+Shift+T can bring back.
const CLOSED_TABS_KEPT: usize = 25;

/// What is remembered about a closed tab so it can be reopened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedTab {
    pub url: String,
    pub title: String,
    /// Position in the strip when it was closed.
    pub index: usize,
    pub pinned: bool,
}

#[derive(Clone, Debug)]
pub struct BrowserTab {
    pub id: TabId,
    pub title: String,
    /// The page's icon (PNG), shared with the renderer's cache.
    pub favicon: Option<Rc<[u8]>>,
    /// Last requested or committed URL; shown in the address bar and used to retry.
    pub url: String,
    /// URL to load once the view exists.
    pub pending: Option<String>,
    pub lifecycle: Lifecycle,
    pub loading: bool,
    /// The page is playing audio (also while muted); such tabs never sleep.
    pub audible: bool,
    pub muted: bool,
    /// Pinned tabs sit at the start of the strip, compact, and are protected from sleeping.
    pub pinned: bool,
    /// The engine's id of the current navigation; completions of older ones are ignored.
    pub navigation: Option<u64>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// When the current load started; drives the progress bar.
    pub load_started: Option<Instant>,
    /// When the last load finished; the progress bar fades out after it.
    pub load_finished: Option<Instant>,
    /// The current load has outlasted the policy's loading protection and was logged as such.
    pub load_overdue: bool,
    /// Set while a Drift error page is shown instead of `url`.
    pub showing_error: bool,
    /// The address before the current navigation started, until the new page commits: shown
    /// again if the navigation is cancelled (stopped, or it was a download), which leaves the
    /// page as it was.
    pub url_before_load: Option<String>,
    /// The next navigation is our own error page, not a user navigation.
    pub expect_error_page: bool,
    /// When the tab last stopped being the active one (`None` while it is active or never was).
    pub last_active: Option<Instant>,
    /// How the next navigation began, when Drift starts it; `None` means the page did (a link).
    pub next_visit: Option<VisitSource>,
    /// How the current navigation began.
    pub visit: VisitSource,
    /// The page shown, as stored in history (`None` for pages history skips). Title updates
    /// and in-page address changes are compared against it.
    pub history_url: Option<String>,
    /// Title updates still written for `history_url`; caps writes from pages that keep
    /// changing their title (unread counters, tickers).
    pub title_updates_left: u8,
    /// The view's page zoom in percent, as the engine last reported it (100 for a new view).
    /// Opened by a page (popup or `target=_blank`): if all it does is download, it closes.
    pub popup: bool,
    pub zoom: u16,
    /// The site `zoom` belongs to; `None` until the view shows a page. Zoom changes are saved for
    /// this site, and a page from another site gets that site's zoom.
    pub zoom_host: Option<String>,
}

impl BrowserTab {
    fn new(id: TabId, url: String) -> Self {
        Self {
            id,
            title: String::new(),
            favicon: None,
            url: url.clone(),
            pending: Some(url),
            lifecycle: Lifecycle::NotCreated,
            loading: false,
            audible: false,
            muted: false,
            pinned: false,
            navigation: None,
            can_go_back: false,
            can_go_forward: false,
            load_started: None,
            load_finished: None,
            load_overdue: false,
            showing_error: false,
            url_before_load: None,
            expect_error_page: false,
            last_active: None,
            next_visit: None,
            visit: VisitSource::Link,
            history_url: None,
            title_updates_left: 0,
            popup: false,
            zoom: DEFAULT_PERCENT,
            zoom_host: None,
        }
    }

    pub fn is_new_tab_page(&self) -> bool {
        self.url == NEW_TAB_URL
    }

    pub fn is_performance_page(&self) -> bool {
        self.url == PERFORMANCE_URL
    }

    /// Title for the tab strip and window: the page title, else its URL; "New Tab" for the
    /// new-tab page.
    pub fn display_title(&self) -> &str {
        if self.is_new_tab_page() {
            NEW_TAB_TITLE
        } else if self.title.trim().is_empty() {
            &self.url
        } else {
            &self.title
        }
    }

    /// Text for the address bar: empty on the new-tab page so the user can type straight away,
    /// the `drift://` name on other internal pages.
    pub fn display_url(&self) -> &str {
        if self.is_new_tab_page() {
            ""
        } else {
            internal_page_name(&self.url).unwrap_or(&self.url)
        }
    }
}

#[derive(Debug, Default)]
pub struct TabManager {
    /// In strip order.
    tabs: Vec<BrowserTab>,
    active: Option<TabId>,
    next_id: u64,
    /// Most recently closed last.
    closed: VecDeque<ClosedTab>,
}

impl TabManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a tab that will load `url`. It is not activated.
    pub fn open(&mut self, url: String) -> TabId {
        let index = self.tabs.len();
        self.insert(index, url)
    }

    /// Pinned tabs are always the first `pinned_count()` tabs.
    pub fn pinned_count(&self) -> usize {
        self.tabs.iter().take_while(|t| t.pinned).count()
    }

    /// Pins or unpins a tab, moving it to the end of the pinned group or the start of the rest.
    pub fn set_pinned(&mut self, id: TabId, pinned: bool) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        if self.tabs[index].pinned == pinned {
            return;
        }
        let mut tab = self.tabs.remove(index);
        tab.pinned = pinned;
        let to = self.pinned_count();
        self.tabs.insert(to, tab);
    }

    /// Moves a tab to `index` within its group (pinned tabs stay before the others).
    pub fn move_tab(&mut self, id: TabId, index: usize) {
        let Some(from) = self.index_of(id) else {
            return;
        };
        let pinned = self.pinned_count();
        let (lo, hi) = if self.tabs[from].pinned {
            (0, pinned - 1)
        } else {
            (pinned, self.tabs.len() - 1)
        };
        let to = index.clamp(lo, hi);
        if to != from {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
        }
    }

    /// Reopens the most recently closed tab at its old position (clamped). It is not activated.
    pub fn reopen_closed(&mut self) -> Option<TabId> {
        let closed = self.closed.pop_back()?;
        let pinned = self.pinned_count();
        let index = if closed.pinned {
            closed.index.min(pinned)
        } else {
            closed.index.clamp(pinned, self.tabs.len())
        };
        let id = self.insert(index, closed.url);
        if let Some(tab) = self.get_mut(id) {
            tab.title = closed.title;
            tab.pinned = closed.pinned;
        }
        Some(id)
    }

    pub fn has_closed(&self) -> bool {
        !self.closed.is_empty()
    }

    /// Inserts a tab right after `opener` (at the end if it is gone). It is not activated.
    pub fn open_after(&mut self, opener: TabId, url: String) -> TabId {
        let index = self.index_of(opener).map_or(self.tabs.len(), |i| i + 1);
        // New tabs are never pinned, so they never land inside the pinned group.
        let index = index.max(self.pinned_count());
        self.insert(index, url)
    }

    fn insert(&mut self, index: usize, url: String) -> TabId {
        self.next_id += 1;
        let id = TabId(self.next_id);
        self.tabs.insert(index, BrowserTab::new(id, url));
        id
    }

    /// The tab `offset` places from the active one, wrapping around (Ctrl+Tab, Ctrl+Shift+Tab).
    pub fn neighbor(&self, offset: isize) -> Option<TabId> {
        let len = self.tabs.len() as isize;
        let index = self.active.and_then(|a| self.index_of(a))? as isize;
        let target = (index + offset).rem_euclid(len);
        self.tabs.get(target as usize).map(|t| t.id)
    }

    /// The tab at `index` in strip order (Ctrl+1…8).
    pub fn nth(&self, index: usize) -> Option<TabId> {
        self.tabs.get(index).map(|t| t.id)
    }

    /// The rightmost tab (Ctrl+9).
    pub fn last(&self) -> Option<TabId> {
        self.tabs.last().map(|t| t.id)
    }

    /// Makes `id` the active tab. Returns the previously active tab, if it changed.
    pub fn activate(&mut self, id: TabId, now: Instant) -> Option<TabId> {
        if self.active == Some(id) || self.get(id).is_none() {
            return None;
        }
        let previous = self.active.replace(id);
        if let Some(prev) = previous.and_then(|p| self.get_mut(p)) {
            prev.last_active = Some(now);
        }
        if let Some(tab) = self.get_mut(id) {
            tab.last_active = None;
        }
        previous
    }

    /// Removes a tab. If it was active, the tab to its right (else left) becomes active and is
    /// returned as `next_active`.
    pub fn close(&mut self, id: TabId, now: Instant) -> Option<Closed> {
        let index = self.index_of(id)?;
        let tab = self.tabs.remove(index);
        if self.closed.len() == CLOSED_TABS_KEPT {
            self.closed.pop_front();
        }
        self.closed.push_back(ClosedTab {
            url: tab.url.clone(),
            title: tab.title.clone(),
            index,
            pinned: tab.pinned,
        });
        let mut next_active = None;
        if self.active == Some(id) {
            self.active = None;
            let neighbor = self
                .tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|i| self.tabs.get(i)))
                .map(|t| t.id);
            if let Some(next) = neighbor {
                self.activate(next, now);
                next_active = Some(next);
            }
        }
        Some(Closed { tab, next_active })
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active
    }

    pub fn active(&self) -> Option<&BrowserTab> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn get(&self, id: TabId) -> Option<&BrowserTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn get_mut(&mut self, id: TabId) -> Option<&mut BrowserTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &BrowserTab> {
        self.tabs.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut BrowserTab> {
        self.tabs.iter_mut()
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }
}

#[derive(Debug)]
pub struct Closed {
    pub tab: BrowserTab,
    pub next_active: Option<TabId>,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn manager(n: usize) -> (TabManager, Vec<TabId>) {
        let mut m = TabManager::new();
        let ids = (0..n)
            .map(|i| m.open(format!("https://{i}.test")))
            .collect();
        (m, ids)
    }

    #[test]
    fn open_assigns_unique_ids_in_order_without_activating() {
        let (m, ids) = manager(3);
        assert_eq!(ids, vec![TabId(1), TabId(2), TabId(3)]);
        assert_eq!(m.active_id(), None);
        let tab = m.get(TabId(2)).unwrap();
        assert_eq!(tab.lifecycle, Lifecycle::NotCreated);
        assert_eq!(tab.pending.as_deref(), Some("https://1.test"));
    }

    #[test]
    fn activate_reports_previous_and_stamps_it() {
        let (mut m, ids) = manager(2);
        let t0 = Instant::now();
        assert_eq!(m.activate(ids[0], t0), None);
        let t1 = t0 + Duration::from_secs(5);
        assert_eq!(m.activate(ids[1], t1), Some(ids[0]));
        assert_eq!(m.get(ids[0]).unwrap().last_active, Some(t1));
        assert_eq!(m.get(ids[1]).unwrap().last_active, None);
        // Re-activating the active tab is a no-op.
        assert_eq!(m.activate(ids[1], t1), None);
        // Unknown tabs are ignored.
        assert_eq!(m.activate(TabId(99), t1), None);
        assert_eq!(m.active_id(), Some(ids[1]));
    }

    #[test]
    fn closing_the_active_tab_activates_its_right_neighbor() {
        let (mut m, ids) = manager(3);
        let now = Instant::now();
        m.activate(ids[1], now);
        let closed = m.close(ids[1], now).unwrap();
        assert_eq!(closed.tab.id, ids[1]);
        assert_eq!(closed.next_active, Some(ids[2]));
        assert_eq!(m.active_id(), Some(ids[2]));
    }

    #[test]
    fn closing_the_last_tab_in_the_strip_activates_its_left_neighbor() {
        let (mut m, ids) = manager(3);
        let now = Instant::now();
        m.activate(ids[2], now);
        assert_eq!(m.close(ids[2], now).unwrap().next_active, Some(ids[1]));
    }

    #[test]
    fn closing_a_background_tab_keeps_the_active_one() {
        let (mut m, ids) = manager(3);
        let now = Instant::now();
        m.activate(ids[0], now);
        assert_eq!(m.close(ids[2], now).unwrap().next_active, None);
        assert_eq!(m.active_id(), Some(ids[0]));
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn closing_the_only_tab_leaves_none_active() {
        let (mut m, ids) = manager(1);
        let now = Instant::now();
        m.activate(ids[0], now);
        assert_eq!(m.close(ids[0], now).unwrap().next_active, None);
        assert!(m.is_empty());
        assert_eq!(m.active_id(), None);
        assert!(m.close(ids[0], now).is_none());
    }

    #[test]
    fn open_after_inserts_next_to_the_opener() {
        let (mut m, ids) = manager(3);
        let popup = m.open_after(ids[0], "https://popup.test".into());
        let order: Vec<TabId> = m.iter().map(|t| t.id).collect();
        assert_eq!(order, vec![ids[0], popup, ids[1], ids[2]]);
        // A closed opener puts the tab at the end.
        let orphan = m.open_after(TabId(99), "https://x.test".into());
        assert_eq!(m.last(), Some(orphan));
    }

    #[test]
    fn neighbor_wraps_around() {
        let (mut m, ids) = manager(3);
        assert_eq!(m.neighbor(1), None);
        m.activate(ids[2], Instant::now());
        assert_eq!(m.neighbor(1), Some(ids[0]));
        assert_eq!(m.neighbor(-1), Some(ids[1]));
        m.activate(ids[0], Instant::now());
        assert_eq!(m.neighbor(-1), Some(ids[2]));
    }

    #[test]
    fn nth_and_last() {
        let (m, ids) = manager(3);
        assert_eq!(m.nth(0), Some(ids[0]));
        assert_eq!(m.nth(7), None);
        assert_eq!(m.last(), Some(ids[2]));
    }

    #[test]
    fn new_tab_page_displays_as_new_tab_with_an_empty_address() {
        let mut m = TabManager::new();
        let id = m.open(NEW_TAB_URL.into());
        let tab = m.get_mut(id).unwrap();
        tab.title = "Where to next?".into();
        assert_eq!(tab.display_title(), "New Tab");
        assert_eq!(tab.display_url(), "");
        tab.url = "https://example.com/".into();
        tab.title = "  ".into();
        assert_eq!(tab.display_title(), "https://example.com/");
        tab.title = "Example Domain".into();
        assert_eq!(tab.display_title(), "Example Domain");
        assert_eq!(tab.display_url(), "https://example.com/");
    }

    #[test]
    fn reopening_closed_tabs_restores_them_in_place_newest_first() {
        let (mut m, ids) = manager(3);
        let now = Instant::now();
        m.activate(ids[0], now);
        m.close(ids[1], now);
        m.close(ids[2], now);
        let last = m.reopen_closed().unwrap();
        assert_eq!(m.get(last).unwrap().url, "https://2.test");
        let first = m.reopen_closed().unwrap();
        assert_eq!(m.get(first).unwrap().url, "https://1.test");
        let order: Vec<&str> = m.iter().map(|t| t.url.as_str()).collect();
        assert_eq!(
            order,
            vec!["https://0.test", "https://1.test", "https://2.test"]
        );
        assert!(!m.has_closed());
        assert_eq!(m.reopen_closed(), None);
    }

    #[test]
    fn the_closed_stack_is_bounded() {
        let mut m = TabManager::new();
        let now = Instant::now();
        for i in 0..CLOSED_TABS_KEPT + 5 {
            let id = m.open(format!("https://{i}.test"));
            m.close(id, now);
        }
        let mut reopened = 0;
        while m.reopen_closed().is_some() {
            reopened += 1;
        }
        assert_eq!(reopened, CLOSED_TABS_KEPT);
    }

    #[test]
    fn pinning_moves_tabs_to_the_pinned_group() {
        let (mut m, ids) = manager(4);
        m.set_pinned(ids[2], true);
        m.set_pinned(ids[3], true);
        let order: Vec<TabId> = m.iter().map(|t| t.id).collect();
        assert_eq!(order, vec![ids[2], ids[3], ids[0], ids[1]]);
        assert_eq!(m.pinned_count(), 2);
        // Unpinning puts it first among the unpinned tabs.
        m.set_pinned(ids[2], false);
        let order: Vec<TabId> = m.iter().map(|t| t.id).collect();
        assert_eq!(order, vec![ids[3], ids[2], ids[0], ids[1]]);
    }

    #[test]
    fn moving_stays_within_the_group() {
        let (mut m, ids) = manager(4);
        m.set_pinned(ids[0], true);
        // [0p, 1, 2, 3]: an unpinned tab can't move into the pinned group, and vice versa.
        m.move_tab(ids[3], 0);
        assert_eq!(m.index_of(ids[3]), Some(1));
        m.move_tab(ids[0], 9);
        assert_eq!(m.index_of(ids[0]), Some(0));
        m.move_tab(ids[1], 9);
        assert_eq!(m.iter().last().map(|t| t.id), Some(ids[1]));
    }

    #[test]
    fn new_and_reopened_tabs_respect_the_pinned_group() {
        let (mut m, ids) = manager(3);
        m.set_pinned(ids[0], true);
        m.set_pinned(ids[1], true);
        let popup = m.open_after(ids[0], "https://popup.test".into());
        assert_eq!(m.index_of(popup), Some(2));
        let now = Instant::now();
        m.close(ids[1], now);
        let back = m.reopen_closed().unwrap();
        assert!(m.get(back).unwrap().pinned);
        assert!(m.index_of(back).unwrap() < m.pinned_count());
    }

    #[test]
    fn ids_are_never_reused() {
        let (mut m, ids) = manager(1);
        m.close(ids[0], Instant::now());
        assert_eq!(m.open(NEW_TAB_URL.into()), TabId(2));
    }

    #[test]
    fn internal_pages_resolve_and_display_by_their_drift_name() {
        assert_eq!(
            internal_page_url("drift://performance"),
            Some(PERFORMANCE_URL)
        );
        assert_eq!(
            internal_page_url("DRIFT://Performance/"),
            Some(PERFORMANCE_URL)
        );
        assert_eq!(internal_page_url("drift://newtab"), Some(NEW_TAB_URL));
        assert_eq!(internal_page_url("drift://nope"), None);
        let mut tabs = TabManager::new();
        let id = tabs.open(PERFORMANCE_URL.to_owned());
        let tab = tabs.get(id).unwrap();
        assert!(tab.is_performance_page());
        assert_eq!(tab.display_url(), "drift://performance");
    }
}
