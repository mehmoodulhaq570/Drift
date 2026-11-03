/// An axis-aligned rectangle in physical pixels, relative to its parent window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn right(&self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.height
    }
}

/// A rectangle in DIPs (1/96 inch), used by the Direct2D chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Shrinks the rectangle by `d` on every side (never below zero size).
    pub fn inset(&self, d: f32) -> Self {
        Self {
            x: self.x + d,
            y: self.y + d,
            width: (self.width - 2.0 * d).max(0.0),
            height: (self.height - 2.0 * d).max(0.0),
        }
    }

    /// A `size` × `size` square centered in this rectangle.
    pub fn centered_square(&self, size: f32) -> Self {
        Self::new(
            self.x + (self.width - size) / 2.0,
            self.y + (self.height - size) / 2.0,
            size,
            size,
        )
    }
}

/// A straight (non-premultiplied) RGBA color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0x000000, 0.0);

    /// `0xRRGGBB` at the given opacity.
    pub const fn rgba(hex: u32, a: f32) -> Self {
        Self {
            r: ((hex >> 16) & 0xff) as f32 / 255.0,
            g: ((hex >> 8) & 0xff) as f32 / 255.0,
            b: (hex & 0xff) as f32 / 255.0,
            a,
        }
    }

    pub const fn rgb(hex: u32) -> Self {
        Self::rgba(hex, 1.0)
    }

    /// The same color with its opacity multiplied by `factor`.
    pub fn faded(self, factor: f32) -> Self {
        Self {
            a: self.a * factor,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_contains_is_half_open() {
        let r = RectF::new(10.0, 10.0, 20.0, 10.0);
        assert!(r.contains(10.0, 10.0));
        assert!(r.contains(29.9, 19.9));
        assert!(!r.contains(30.0, 15.0));
        assert!(!r.contains(15.0, 20.0));
    }

    #[test]
    fn inset_never_goes_negative() {
        let r = RectF::new(0.0, 0.0, 4.0, 4.0).inset(3.0);
        assert_eq!((r.width, r.height), (0.0, 0.0));
    }

    #[test]
    fn color_from_hex() {
        let c = Color::rgb(0x5B5BF0);
        assert_eq!(c.r, 0x5B as f32 / 255.0);
        assert_eq!(c.b, 0xF0 as f32 / 255.0);
        assert_eq!(c.faded(0.5).a, 0.5);
    }
}
