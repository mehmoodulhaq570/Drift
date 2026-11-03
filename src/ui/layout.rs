//! Window regions in physical pixels: the chrome band, the native address bar and the web content.

use super::theme::size;
use crate::models::Rect;

/// Height of the native address field until it is restyled to the 36 dip pill (toolbar, MVP 0.2).
const FIELD_HEIGHT: i32 = 28;
const FIELD_MARGIN: i32 = 16;

#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
    /// Title bar with the tab strip and caption buttons.
    pub titlebar: Rect,
    pub address_bar: Rect,
    pub content: Rect,
}

/// Converts DIPs to physical pixels, rounding to nearest.
pub fn scale(dips: i32, dpi: u32) -> i32 {
    (dips * dpi as i32 + 48) / 96
}

/// Splits a client area (physical pixels) into title bar, toolbar and web content.
pub fn compute(width: i32, height: i32, dpi: u32) -> Layout {
    let (width, height) = (width.max(0), height.max(0));
    let titlebar = scale(size::TITLEBAR as i32, dpi).min(height);
    let chrome = scale(size::CHROME as i32, dpi).min(height);
    let field_h = scale(FIELD_HEIGHT, dpi).min(chrome - titlebar);
    let field_w = (width - 2 * scale(FIELD_MARGIN, dpi))
        .min(scale(size::ADDRESS_MAX_W as i32, dpi))
        .max(0);
    Layout {
        titlebar: Rect {
            x: 0,
            y: 0,
            width,
            height: titlebar,
        },
        address_bar: Rect {
            x: (width - field_w) / 2,
            y: titlebar + (chrome - titlebar - field_h) / 2,
            width: field_w,
            height: field_h,
        },
        content: Rect {
            x: 0,
            y: chrome,
            width,
            height: height - chrome,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_100_percent() {
        let l = compute(1280, 800, 96);
        assert_eq!(
            l.titlebar,
            Rect {
                x: 0,
                y: 0,
                width: 1280,
                height: 44
            }
        );
        // Centered, capped at the 760 dip maximum, vertically centered in the 48 dip toolbar.
        assert_eq!(
            l.address_bar,
            Rect {
                x: 260,
                y: 54,
                width: 760,
                height: 28
            }
        );
        assert_eq!(
            l.content,
            Rect {
                x: 0,
                y: 92,
                width: 1280,
                height: 708
            }
        );
    }

    #[test]
    fn at_150_percent() {
        let l = compute(1920, 1200, 144);
        assert_eq!(l.titlebar.height, 66);
        assert_eq!(l.content.y, 138);
        assert_eq!(l.address_bar.height, 42);
        assert_eq!(l.address_bar.width, 1140);
        assert_eq!(l.content.bottom(), 1200);
    }

    #[test]
    fn narrow_window_shrinks_the_address_bar() {
        let l = compute(400, 600, 96);
        assert_eq!(l.address_bar.x, 16);
        assert_eq!(l.address_bar.width, 368);
    }

    #[test]
    fn tiny_or_minimized_window_never_goes_negative() {
        let l = compute(0, 0, 96);
        assert_eq!(
            l.content,
            Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0
            }
        );
        assert!(l.address_bar.width >= 0 && l.address_bar.height >= 0);
    }
}
