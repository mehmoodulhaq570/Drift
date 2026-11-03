//! Title-bar layout: logo, tab pills, new-tab button and caption buttons, in DIPs.
//! Pure, so layout and hit testing are unit-tested; `renderer` draws what this computes.

use super::theme::size;
use crate::{
    models::{RectF, TabId},
    platform::window::CaptionButton,
};

const LOGO_X: f32 = 12.0;
const LOGO_SIZE: f32 = 20.0;
/// Where the first tab starts (after the logo).
const TABS_X: f32 = 44.0;
const TAB_GAP: f32 = 4.0;
const TAB_PADDING: f32 = 10.0;
const CLOSE_SIZE: f32 = 20.0;
const CLOSE_MARGIN: f32 = 6.0;
const NEW_TAB_SIZE: f32 = 32.0;
/// Empty title bar kept left of the caption buttons so the window can always be dragged.
const MIN_DRAG: f32 = 40.0;

/// Something interactive in the title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeHit {
    Tab(TabId),
    TabClose(TabId),
    NewTab,
    Caption(CaptionButton),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabSlot {
    pub id: TabId,
    pub rect: RectF,
    /// Favicon or loading spinner.
    pub icon: RectF,
    /// Title area when the close button shows (active or hovered tab).
    pub title: RectF,
    /// Title area without a close button, so narrow inactive tabs keep more of their title.
    pub title_wide: RectF,
    pub close: RectF,
}

#[derive(Debug, PartialEq)]
pub struct StripLayout {
    pub logo: RectF,
    /// Tabs that fit, in strip order. With too many tabs, a run that contains the active one.
    pub tabs: Vec<TabSlot>,
    /// Index of the first shown tab; pass it back as `scroll` so the run stays put.
    pub first: usize,
    pub new_tab: RectF,
    /// Minimize, maximize, close — left to right.
    pub captions: [(CaptionButton, RectF); 3],
}

/// Lays out the title bar for a window `width` DIPs wide. When the tabs overflow, the shown run
/// starts at `scroll` (the previous layout's `first`) and only moves to keep the active tab visible.
pub fn layout(width: f32, tabs: &[TabId], active: Option<TabId>, scroll: usize) -> StripLayout {
    let tab_top = (size::TITLEBAR - size::TAB_HEIGHT) / 2.0;
    let caption_left = width - 3.0 * size::CAPTION_BUTTON_W;
    let available = caption_left - MIN_DRAG - TAB_GAP - NEW_TAB_SIZE - TABS_X;

    // How many tabs fit at minimum width, and which run of them is shown.
    let capacity = (((available + TAB_GAP) / (size::TAB_MIN_W + TAB_GAP)).floor() as usize).max(1);
    let shown = tabs.len().min(capacity);
    let active_index = active
        .and_then(|a| tabs.iter().position(|&t| t == a))
        .unwrap_or(0);
    let first = scroll
        .min(active_index)
        .max((active_index + 1).saturating_sub(shown))
        .min(tabs.len() - shown);
    let tab_w = if shown == 0 {
        size::TAB_IDEAL_W
    } else {
        ((available - TAB_GAP * (shown as f32 - 1.0)) / shown as f32)
            .clamp(size::TAB_MIN_W, size::TAB_IDEAL_W)
    };

    let slots: Vec<TabSlot> = tabs[first..first + shown]
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let rect = RectF::new(
                TABS_X + i as f32 * (tab_w + TAB_GAP),
                tab_top,
                tab_w,
                size::TAB_HEIGHT,
            );
            let mid = rect.y + rect.height / 2.0;
            let icon = RectF::new(
                rect.x + TAB_PADDING,
                mid - size::GLYPH / 2.0,
                size::GLYPH,
                size::GLYPH,
            );
            let close = RectF::new(
                rect.right() - CLOSE_MARGIN - CLOSE_SIZE,
                mid - CLOSE_SIZE / 2.0,
                CLOSE_SIZE,
                CLOSE_SIZE,
            );
            let title_x = icon.right() + 8.0;
            let title = RectF::new(
                title_x,
                rect.y,
                (close.x - 4.0 - title_x).max(0.0),
                rect.height,
            );
            let title_wide = RectF {
                width: (rect.right() - TAB_PADDING - title_x).max(0.0),
                ..title
            };
            TabSlot {
                id,
                rect,
                icon,
                title,
                title_wide,
                close,
            }
        })
        .collect();

    let after_tabs = slots.last().map_or(TABS_X, |s| s.rect.right() + TAB_GAP);
    let caption = |i: f32| {
        RectF::new(
            caption_left + i * size::CAPTION_BUTTON_W,
            0.0,
            size::CAPTION_BUTTON_W,
            size::CAPTION_BUTTON_H,
        )
    };
    StripLayout {
        logo: RectF::new(
            LOGO_X,
            (size::TITLEBAR - LOGO_SIZE) / 2.0,
            LOGO_SIZE,
            LOGO_SIZE,
        ),
        tabs: slots,
        first,
        new_tab: RectF::new(
            after_tabs,
            (size::TITLEBAR - NEW_TAB_SIZE) / 2.0,
            NEW_TAB_SIZE,
            NEW_TAB_SIZE,
        ),
        captions: [
            (CaptionButton::Minimize, caption(0.0)),
            (CaptionButton::Maximize, caption(1.0)),
            (CaptionButton::Close, caption(2.0)),
        ],
    }
}

impl StripLayout {
    /// What is under a point (DIPs); `None` is empty, draggable title bar.
    pub fn hit(&self, x: f32, y: f32) -> Option<ChromeHit> {
        if let Some((button, _)) = self.captions.iter().find(|(_, r)| r.contains(x, y)) {
            return Some(ChromeHit::Caption(*button));
        }
        if let Some(slot) = self.tabs.iter().find(|s| s.rect.contains(x, y)) {
            return Some(if slot.close.contains(x, y) {
                ChromeHit::TabClose(slot.id)
            } else {
                ChromeHit::Tab(slot.id)
            });
        }
        self.new_tab.contains(x, y).then_some(ChromeHit::NewTab)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: u64) -> Vec<TabId> {
        (1..=n).map(TabId).collect()
    }

    #[test]
    fn few_tabs_get_the_ideal_width() {
        let l = layout(1280.0, &ids(3), Some(TabId(1)), 0);
        assert_eq!(l.tabs.len(), 3);
        assert!(l.tabs.iter().all(|s| s.rect.width == size::TAB_IDEAL_W));
        assert_eq!(l.tabs[0].rect.x, TABS_X);
        assert_eq!(l.tabs[1].rect.x, TABS_X + size::TAB_IDEAL_W + TAB_GAP);
        // The new-tab button follows the last tab.
        assert_eq!(l.new_tab.x, l.tabs[2].rect.right() + TAB_GAP);
        // Tabs are vertically centered in the title bar.
        assert_eq!(l.tabs[0].rect.y, 6.0);
    }

    #[test]
    fn many_tabs_shrink_but_leave_room_to_drag() {
        let l = layout(1280.0, &ids(12), Some(TabId(1)), 0);
        assert_eq!(l.tabs.len(), 12);
        let w = l.tabs[0].rect.width;
        assert!((size::TAB_MIN_W..size::TAB_IDEAL_W).contains(&w));
        let caption_left = l.captions[0].1.x;
        assert!(caption_left - l.new_tab.right() >= MIN_DRAG - 0.01);
    }

    #[test]
    fn overflow_keeps_the_active_tab_visible() {
        let tabs = ids(40);
        let l = layout(1280.0, &tabs, Some(TabId(35)), 0);
        assert!(l.tabs.len() < 40);
        // At (about) minimum width: the shown tabs share what is left over.
        let w = l.tabs[0].rect.width;
        assert!((size::TAB_MIN_W..size::TAB_MIN_W + TAB_GAP + 10.0).contains(&w));
        assert_eq!(l.tabs.last().map(|s| s.id), Some(TabId(35)));
        // Without an active tab far right, the strip starts at the first tab.
        let l = layout(1280.0, &tabs, Some(TabId(2)), 0);
        assert_eq!(l.tabs[0].id, TabId(1));
    }

    #[test]
    fn overflow_run_stays_put_while_the_active_tab_is_visible() {
        let tabs = ids(40);
        let far = layout(1280.0, &tabs, Some(TabId(35)), 0);
        // Activating another shown tab does not scroll the strip.
        let first_shown = far.tabs[0].id;
        let l = layout(1280.0, &tabs, Some(first_shown), far.first);
        assert_eq!(l.first, far.first);
        assert_eq!(l.tabs[0].id, first_shown);
        // Activating a hidden tab to the left scrolls just far enough.
        let l = layout(1280.0, &tabs, Some(TabId(3)), far.first);
        assert_eq!(l.tabs[0].id, TabId(3));
        // A stale scroll past the end is clamped.
        let l = layout(1280.0, &ids(5), Some(TabId(1)), 30);
        assert_eq!(l.first, 0);
    }

    #[test]
    fn caption_buttons_sit_at_the_right_edge() {
        let l = layout(1000.0, &ids(1), None, 0);
        let [(min, min_r), (max, _), (close, close_r)] = l.captions;
        assert_eq!(
            (min, max, close),
            (
                CaptionButton::Minimize,
                CaptionButton::Maximize,
                CaptionButton::Close
            )
        );
        assert_eq!(close_r.right(), 1000.0);
        assert_eq!(min_r.x, 1000.0 - 3.0 * size::CAPTION_BUTTON_W);
    }

    #[test]
    fn hit_testing() {
        let l = layout(1280.0, &ids(2), Some(TabId(1)), 0);
        let tab = l.tabs[1];
        assert_eq!(
            l.hit(tab.rect.x + 30.0, 20.0),
            Some(ChromeHit::Tab(TabId(2)))
        );
        let (cx, cy) = (tab.close.x + 10.0, tab.close.y + 10.0);
        assert_eq!(l.hit(cx, cy), Some(ChromeHit::TabClose(TabId(2))));
        assert_eq!(l.hit(l.new_tab.x + 16.0, 22.0), Some(ChromeHit::NewTab));
        assert_eq!(
            l.hit(1279.0, 5.0),
            Some(ChromeHit::Caption(CaptionButton::Close))
        );
        // Between the new-tab button and the caption buttons: draggable title bar.
        assert_eq!(l.hit(l.new_tab.right() + 20.0, 20.0), None);
        // The gap between tabs is draggable too.
        assert_eq!(l.hit(l.tabs[0].rect.right() + 1.0, 20.0), None);
    }

    #[test]
    fn tiny_window_still_shows_one_tab() {
        let l = layout(100.0, &ids(3), Some(TabId(3)), 0);
        assert_eq!(l.tabs.len(), 1);
        assert_eq!(l.tabs[0].id, TabId(3));
        assert!(l.tabs[0].title.width >= 0.0);
        assert!(l.tabs[0].title_wide.width >= l.tabs[0].title.width);
    }

    #[test]
    fn no_tabs() {
        let l = layout(1280.0, &[], None, 0);
        assert!(l.tabs.is_empty());
        assert_eq!(l.new_tab.x, TABS_X);
    }
}
