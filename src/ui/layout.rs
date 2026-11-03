//! DIP ↔ physical-pixel conversion for the child windows (page host, address field).

use crate::models::{Rect, RectF};

/// Converts DIPs to physical pixels, rounding to nearest.
pub fn scale(dips: i32, dpi: u32) -> i32 {
    (dips * dpi as i32 + 48) / 96
}

/// Converts a DIP rectangle to physical pixels by rounding its edges, so neighbors stay flush.
pub fn to_physical(r: RectF, dpi: u32) -> Rect {
    let s = dpi as f32 / 96.0;
    let (left, top) = ((r.x * s).round() as i32, (r.y * s).round() as i32);
    let (right, bottom) = (
        (r.right() * s).round() as i32,
        (r.bottom() * s).round() as i32,
    );
    Rect {
        x: left,
        y: top,
        width: (right - left).max(0),
        height: (bottom - top).max(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_rounds_to_nearest() {
        assert_eq!(scale(44, 96), 44);
        assert_eq!(scale(44, 144), 66);
        assert_eq!(scale(92, 120), 115);
    }

    #[test]
    fn identity_at_100_percent() {
        assert_eq!(
            to_physical(RectF::new(8.0, 92.0, 1264.0, 700.0), 96),
            Rect {
                x: 8,
                y: 92,
                width: 1264,
                height: 700
            }
        );
    }

    #[test]
    fn edges_round_independently_at_125_percent() {
        // 8 dip → 10 px; right edge 8 + 1264 = 1272 dip → 1590 px.
        let r = to_physical(RectF::new(8.0, 92.0, 1264.0, 700.0), 120);
        assert_eq!((r.x, r.y, r.right(), r.bottom()), (10, 115, 1590, 990));
    }

    #[test]
    fn empty_rect_never_goes_negative() {
        let r = to_physical(RectF::new(5.0, 5.0, 0.0, 0.0), 144);
        assert_eq!((r.width, r.height), (0, 0));
    }
}
