//! The bookmarks bar under the toolbar, in DIPs. Pure: chip widths are measured by the caller.

use super::theme::size;
use crate::models::RectF;

const EDGE: f32 = 8.0;
const GAP: f32 = 2.0;
pub const ITEM_HEIGHT: f32 = 28.0;
const PAD_LEFT: f32 = 8.0;
const ICON_GAP: f32 = 6.0;
const PAD_RIGHT: f32 = 10.0;
/// Longer titles end in an ellipsis.
const MAX_TITLE: f32 = 150.0;
/// The » button that lists the bookmarks that don't fit.
const OVERFLOW_W: f32 = 28.0;

/// One bookmark on the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarSlot {
    /// Index in the bar folder's children.
    pub index: usize,
    pub rect: RectF,
    pub icon: RectF,
    /// Empty width for a bookmark without a title (icon only).
    pub title: RectF,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarLayout {
    /// The whole row.
    pub row: RectF,
    /// The bookmarks that fit, left to right.
    pub items: Vec<BarSlot>,
    /// » when some don't fit; lists the rest.
    pub overflow: Option<RectF>,
    /// "Other bookmarks" at the right end, when it has anything in it.
    pub other: Option<BarSlot>,
}

/// Width of a chip whose title is `title_w` DIPs wide (0: icon only).
pub fn chip_width(title_w: f32) -> f32 {
    if title_w <= 0.0 {
        PAD_LEFT + size::GLYPH + PAD_LEFT
    } else {
        PAD_LEFT + size::GLYPH + ICON_GAP + title_w.min(MAX_TITLE) + PAD_RIGHT
    }
}

/// Lays out the bar row starting at `top` in a window `width` DIPs wide. `chips` are the chip
/// widths of the bar's bookmarks in order ([`chip_width`]), `other` the "Other bookmarks" chip.
pub fn layout(width: f32, top: f32, chips: &[f32], other: Option<f32>) -> BarLayout {
    let row = RectF::new(0.0, top, width.max(0.0), size::BOOKMARK_BAR);
    let y = top + (size::BOOKMARK_BAR - ITEM_HEIGHT) / 2.0;
    let slot = |index, x: f32, w: f32| {
        let icon = RectF::new(
            x + PAD_LEFT,
            y + (ITEM_HEIGHT - size::GLYPH) / 2.0,
            size::GLYPH,
            size::GLYPH,
        );
        let title_x = icon.right() + ICON_GAP;
        BarSlot {
            index,
            rect: RectF::new(x, y, w, ITEM_HEIGHT),
            icon,
            title: RectF::new(
                title_x,
                y,
                (x + w - PAD_RIGHT - title_x).max(0.0),
                ITEM_HEIGHT,
            ),
        }
    };
    let mut right = width - EDGE;
    let other = other.map(|w| {
        let w = w.min((right - EDGE).max(0.0));
        right -= w + GAP;
        slot(usize::MAX, right + GAP, w)
    });
    let total: f32 = chips.iter().map(|w| w + GAP).sum::<f32>() - GAP;
    let overflow = (EDGE + total > right).then(|| {
        right -= OVERFLOW_W + GAP;
        RectF::new(right + GAP, y, OVERFLOW_W, ITEM_HEIGHT)
    });
    let mut items = Vec::new();
    let mut x = EDGE;
    for (index, &w) in chips.iter().enumerate() {
        if x + w > right {
            break;
        }
        items.push(slot(index, x, w));
        x += w + GAP;
    }
    BarLayout {
        row,
        items,
        overflow,
        other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOP: f32 = 92.0;

    #[test]
    fn chips_line_up_from_the_left() {
        let bar = layout(1280.0, TOP, &[100.0, 60.0], None);
        assert_eq!(bar.row, RectF::new(0.0, 92.0, 1280.0, size::BOOKMARK_BAR));
        assert_eq!(bar.items.len(), 2);
        assert_eq!(bar.items[0].rect, RectF::new(8.0, 94.0, 100.0, 28.0));
        assert_eq!(bar.items[1].rect.x, 110.0);
        assert!(bar.items[0].title.x > bar.items[0].icon.right());
        assert_eq!((bar.overflow, bar.other), (None, None));
    }

    #[test]
    fn titles_are_capped_and_empty_titles_show_only_the_icon() {
        assert_eq!(chip_width(1000.0), chip_width(MAX_TITLE));
        assert_eq!(chip_width(0.0), 32.0);
        let bar = layout(1280.0, TOP, &[chip_width(0.0)], None);
        assert_eq!(bar.items[0].title.width, 0.0);
    }

    #[test]
    fn what_doesnt_fit_goes_behind_the_overflow_button() {
        let bar = layout(500.0, TOP, &[150.0; 5], Some(120.0));
        let other = bar.other.unwrap();
        assert_eq!(other.rect.right(), 492.0);
        let overflow = bar.overflow.unwrap();
        assert!(overflow.right() <= other.rect.x);
        let last = bar.items.last().unwrap();
        assert!(last.rect.right() <= overflow.x);
        assert_eq!(bar.items.len(), 2);
    }

    #[test]
    fn no_overflow_when_everything_fits_exactly() {
        // 8 + 3 × 100 + 2 × 2 = 312 = width − 8.
        let bar = layout(320.0, TOP, &[100.0; 3], None);
        assert_eq!((bar.items.len(), bar.overflow), (3, None));
    }

    #[test]
    fn tiny_window_never_goes_negative() {
        let bar = layout(10.0, TOP, &[100.0], Some(100.0));
        assert!(bar.items.is_empty());
        assert!(bar.other.unwrap().rect.width >= 0.0);
    }
}
