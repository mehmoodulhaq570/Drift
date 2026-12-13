//! The whole chrome layout in DIPs — title bar, toolbar and page card — and hit testing over it.

use super::{
    bookmark_bar::{self, BarLayout},
    tab_strip::{self, StripLayout},
    theme::size,
    toolbar::{self, ToolbarLayout},
};
use crate::{
    models::{RectF, TabId},
    platform::window::CaptionButton,
};

/// Something interactive in the chrome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeHit {
    Tab(TabId),
    TabClose(TabId),
    NewTab,
    Caption(CaptionButton),
    Back,
    Forward,
    Reload,
    Menu,
    Address,
    /// The star in the address pill.
    Star,
    /// The zoom chip in the address pill (resets the zoom).
    Zoom,
    /// The lock at the start of the address pill: the site's info and permissions.
    Site,
    /// The downloads button (shows the downloads flyout).
    Downloads,
    /// A bookmark on the bar, by index in the bar folder.
    BarItem(usize),
    /// » on the bar: the bookmarks that don't fit.
    BarOverflow,
    /// "Other bookmarks" on the bar.
    BarOther,
}

#[derive(Debug, PartialEq)]
pub struct ChromeLayout {
    pub strip: StripLayout,
    pub toolbar: ToolbarLayout,
    /// The floating page card that hosts the web content.
    pub page: RectF,
    /// In full screen the page fills the window and there is no chrome.
    pub fullscreen: bool,
    /// The active page can be bookmarked, so the star is shown.
    pub star: bool,
    /// The active page belongs to a site, so the lock opens its info.
    pub site: bool,
    /// The bookmarks bar, when shown (never in full screen).
    pub bar: Option<BarLayout>,
}

pub struct ChromeInput<'a> {
    /// Client size in DIPs.
    pub width: f32,
    pub height: f32,
    pub tabs: &'a [TabId],
    /// The first `pinned` tabs are pinned.
    pub pinned: usize,
    pub active: Option<TabId>,
    pub scroll: usize,
    pub fullscreen: bool,
    /// Sleeping or discarded tabs (shows the memory pill).
    pub resting: usize,
    /// Show the star (the active page can be bookmarked).
    pub star: bool,
    /// Show the zoom chip (the active page isn't at 100 %).
    pub zoom: bool,
    /// The lock opens the site's info (the active page belongs to a site).
    pub site: bool,
    /// Show the downloads button (something was downloaded in this run).
    pub downloads: bool,
    /// Show the bookmarks bar.
    pub bar: Option<BarInput<'a>>,
    /// An InPrivate window: the title bar says so.
    pub in_private: bool,
}

/// The bookmarks bar's chips, measured by the caller ([`bookmark_bar::chip_width`]).
#[derive(Clone, Copy, Debug)]
pub struct BarInput<'a> {
    pub chips: &'a [f32],
    /// The "Other bookmarks" chip, if it has anything in it.
    pub other: Option<f32>,
}

pub fn layout(input: &ChromeInput) -> ChromeLayout {
    let (w, h) = (input.width.max(0.0), input.height.max(0.0));
    let bar = input
        .bar
        .filter(|_| !input.fullscreen)
        .map(|b| bookmark_bar::layout(w, size::CHROME, b.chips, b.other));
    let top = size::CHROME
        + if bar.is_some() {
            size::BOOKMARK_BAR
        } else {
            0.0
        };
    let page = if input.fullscreen {
        RectF::new(0.0, 0.0, w, h)
    } else {
        let inset = size::PAGE_INSET;
        RectF::new(
            inset,
            top.min(h),
            (w - 2.0 * inset).max(0.0),
            (h - top - inset).max(0.0),
        )
    };
    ChromeLayout {
        strip: tab_strip::layout_with_label(
            w,
            input.tabs,
            input.pinned,
            input.active,
            input.scroll,
            input.in_private,
        ),
        toolbar: toolbar::layout(w, input.resting > 0, input.zoom, input.downloads),
        page,
        fullscreen: input.fullscreen,
        star: input.star,
        site: input.site,
        bar,
    }
}

impl ChromeLayout {
    /// What is under a point (DIPs); `None` is empty title bar, toolbar or page.
    pub fn hit(&self, x: f32, y: f32) -> Option<ChromeHit> {
        if self.fullscreen {
            return None;
        }
        if y < size::TITLEBAR {
            return self.strip.hit(x, y);
        }
        if y >= size::CHROME {
            return self.bar.as_ref().and_then(|bar| bar_hit(bar, x, y));
        }
        let t = &self.toolbar;
        if self.star && t.star.contains(x, y) {
            return Some(ChromeHit::Star);
        }
        if t.zoom.is_some_and(|z| z.contains(x, y)) {
            return Some(ChromeHit::Zoom);
        }
        if self.site && t.site.contains(x, y) {
            return Some(ChromeHit::Site);
        }
        if t.downloads.is_some_and(|d| d.contains(x, y)) {
            return Some(ChromeHit::Downloads);
        }
        [
            (t.back, ChromeHit::Back),
            (t.forward, ChromeHit::Forward),
            (t.reload, ChromeHit::Reload),
            (t.menu, ChromeHit::Menu),
            (t.address, ChromeHit::Address),
        ]
        .into_iter()
        .find_map(|(r, hit)| r.contains(x, y).then_some(hit))
    }

    /// Height of the band the chrome paints into (title bar, toolbar, bookmarks bar, progress
    /// bar).
    pub fn chrome_height(&self) -> f32 {
        if self.fullscreen { 0.0 } else { self.page.y }
    }
}

fn bar_hit(bar: &BarLayout, x: f32, y: f32) -> Option<ChromeHit> {
    if !bar.row.contains(x, y) {
        return None;
    }
    if let Some(slot) = bar.items.iter().find(|s| s.rect.contains(x, y)) {
        return Some(ChromeHit::BarItem(slot.index));
    }
    if bar.overflow.is_some_and(|r| r.contains(x, y)) {
        return Some(ChromeHit::BarOverflow);
    }
    bar.other
        .filter(|s| s.rect.contains(x, y))
        .map(|_| ChromeHit::BarOther)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(fullscreen: bool) -> ChromeInput<'static> {
        ChromeInput {
            width: 1280.0,
            height: 800.0,
            tabs: &[TabId(1)],
            pinned: 0,
            active: Some(TabId(1)),
            scroll: 0,
            fullscreen,
            resting: 0,
            star: true,
            zoom: false,
            site: false,
            downloads: false,
            bar: None,
            in_private: false,
        }
    }

    #[test]
    fn page_card_is_inset_below_the_chrome() {
        let l = layout(&input(false));
        assert_eq!(l.page, RectF::new(8.0, 92.0, 1264.0, 700.0));
        assert_eq!(l.chrome_height(), 92.0);
    }

    #[test]
    fn full_screen_page_fills_the_window_and_has_no_hits() {
        let l = layout(&input(true));
        assert_eq!(l.page, RectF::new(0.0, 0.0, 1280.0, 800.0));
        assert_eq!(l.hit(20.0, 20.0), None);
        assert_eq!(l.chrome_height(), 0.0);
    }

    #[test]
    fn toolbar_hits() {
        let l = layout(&input(false));
        assert_eq!(l.hit(20.0, 60.0), Some(ChromeHit::Back));
        assert_eq!(l.hit(60.0, 60.0), Some(ChromeHit::Forward));
        assert_eq!(l.hit(100.0, 60.0), Some(ChromeHit::Reload));
        assert_eq!(l.hit(1260.0, 60.0), Some(ChromeHit::Menu));
        assert_eq!(l.hit(640.0, 68.0), Some(ChromeHit::Address));
        // The star at the pill's right end (pill 260…1020).
        assert_eq!(l.hit(1000.0, 68.0), Some(ChromeHit::Star));
        let no_star = layout(&ChromeInput {
            star: false,
            ..input(false)
        });
        assert_eq!(no_star.hit(1000.0, 68.0), Some(ChromeHit::Address));
        // The zoom chip, left of the star (star 988…1016, chip 934…986).
        let zoomed = layout(&ChromeInput {
            zoom: true,
            site: false,
            ..input(false)
        });
        assert_eq!(zoomed.hit(960.0, 68.0), Some(ChromeHit::Zoom));
        assert_eq!(l.hit(960.0, 68.0), Some(ChromeHit::Address));
        // Between the reload button and the pill.
        assert_eq!(l.hit(200.0, 68.0), None);
        // Title bar hits come from the tab strip.
        assert_eq!(l.hit(100.0, 20.0), Some(ChromeHit::Tab(TabId(1))));
        // The page itself is not chrome.
        assert_eq!(l.hit(640.0, 400.0), None);
    }

    #[test]
    fn bookmarks_bar_pushes_the_page_down_and_hits_its_chips() {
        let chips = [100.0, 100.0];
        let l = layout(&ChromeInput {
            bar: Some(BarInput {
                chips: &chips,
                other: Some(120.0),
            }),
            ..input(false)
        });
        assert_eq!(l.page.y, 124.0);
        assert_eq!(l.chrome_height(), 124.0);
        assert_eq!(l.hit(50.0, 108.0), Some(ChromeHit::BarItem(0)));
        assert_eq!(l.hit(150.0, 108.0), Some(ChromeHit::BarItem(1)));
        assert_eq!(l.hit(1200.0, 108.0), Some(ChromeHit::BarOther));
        assert_eq!(l.hit(600.0, 108.0), None);
        assert_eq!(l.hit(50.0, 130.0), None, "the page");
        // Hidden in full screen.
        let full = layout(&ChromeInput {
            bar: Some(BarInput {
                chips: &chips,
                other: None,
            }),
            ..input(true)
        });
        assert!(full.bar.is_none());
    }

    #[test]
    fn tiny_window_never_goes_negative() {
        let l = layout(&ChromeInput {
            width: 0.0,
            height: 0.0,
            ..input(false)
        });
        assert!(l.page.width >= 0.0 && l.page.height >= 0.0);
    }
}
