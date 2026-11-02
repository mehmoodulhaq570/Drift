use crate::models::Rect;

/// Heights and margins in DIPs.
const BAR_HEIGHT: i32 = 44;
const BAR_MARGIN: i32 = 8;
const FIELD_HEIGHT: i32 = 28;

#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
    pub address_bar: Rect,
    pub content: Rect,
}

/// Converts DIPs to physical pixels, rounding to nearest.
pub fn scale(dips: i32, dpi: u32) -> i32 {
    (dips * dpi as i32 + 48) / 96
}

/// Splits a client area (physical pixels) into the address strip and the web content.
pub fn compute(width: i32, height: i32, dpi: u32) -> Layout {
    let bar = scale(BAR_HEIGHT, dpi).min(height.max(0));
    let margin = scale(BAR_MARGIN, dpi);
    let field = scale(FIELD_HEIGHT, dpi).min(bar);
    Layout {
        address_bar: Rect {
            x: margin,
            y: (bar - field) / 2,
            width: (width - 2 * margin).max(0),
            height: field,
        },
        content: Rect {
            x: 0,
            y: bar,
            width: width.max(0),
            height: (height - bar).max(0),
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
            l.address_bar,
            Rect {
                x: 8,
                y: 8,
                width: 1264,
                height: 28
            }
        );
        assert_eq!(
            l.content,
            Rect {
                x: 0,
                y: 44,
                width: 1280,
                height: 756
            }
        );
    }

    #[test]
    fn at_150_percent() {
        let l = compute(1920, 1200, 144);
        assert_eq!(l.content.y, 66);
        assert_eq!(l.address_bar.height, 42);
        assert_eq!(l.content.bottom(), 1200);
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
