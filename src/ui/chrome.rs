//! The whole chrome layout in DIPs — title bar, toolbar and page card — and hit testing over it.

use super::{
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
}

#[derive(Debug, PartialEq)]
pub struct ChromeLayout {
    pub strip: StripLayout,
    pub toolbar: ToolbarLayout,
    /// The floating page card that hosts the web content.
    pub page: RectF,
    /// In full screen the page fills the window and there is no chrome.
    pub fullscreen: bool,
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
}

pub fn layout(input: &ChromeInput) -> ChromeLayout {
    let (w, h) = (input.width.max(0.0), input.height.max(0.0));
    let page = if input.fullscreen {
        RectF::new(0.0, 0.0, w, h)
    } else {
        let inset = size::PAGE_INSET;
        RectF::new(
            inset,
            size::CHROME.min(h),
            (w - 2.0 * inset).max(0.0),
            (h - size::CHROME - inset).max(0.0),
        )
    };
    ChromeLayout {
        strip: tab_strip::layout(w, input.tabs, input.pinned, input.active, input.scroll),
        toolbar: toolbar::layout(w, input.resting > 0),
        page,
        fullscreen: input.fullscreen,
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
            return None;
        }
        let t = &self.toolbar;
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

    /// Height of the band the chrome paints into (title bar, toolbar, progress bar).
    pub fn chrome_height(&self) -> f32 {
        if self.fullscreen { 0.0 } else { size::CHROME }
    }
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
        // Between the reload button and the pill.
        assert_eq!(l.hit(200.0, 68.0), None);
        // Title bar hits come from the tab strip.
        assert_eq!(l.hit(100.0, 20.0), Some(ChromeHit::Tab(TabId(1))));
        // The page itself is not chrome.
        assert_eq!(l.hit(640.0, 400.0), None);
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
