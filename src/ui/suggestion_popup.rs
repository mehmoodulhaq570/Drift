//! The address bar dropdown (ADR 0010): a popup window under the address pill, drawn with
//! Direct2D, that never takes the keyboard from the address field. It only shows rows; the app
//! decides what they are and what choosing one does.

use std::collections::HashMap;

use windows::{Win32::Foundation::HWND, core::Result};

use super::{
    icons::{self, Icon},
    theme::{self, font},
};
use crate::{
    browser::suggest::{Kind, Suggestion},
    models::{Rect, RectF},
    platform::{
        canvas::{Align, Canvas, Image, TextFormat, Weight},
        window,
    },
};

/// Row height and the popup's inner padding, in DIPs.
pub const ROW_HEIGHT: f32 = 36.0;
const PADDING: f32 = 6.0;
/// Gap between the address pill and the popup.
pub const GAP: f32 = 4.0;
const ICON: f32 = 16.0;
/// The star after a bookmark row's text.
const STAR: f32 = 14.0;

/// The popup's height for `rows` rows, in DIPs.
pub fn height(rows: usize) -> f32 {
    rows as f32 * ROW_HEIGHT + 2.0 * PADDING
}

/// The row under `y` (DIPs from the popup's top), if any.
pub fn row_at(y: f32, rows: usize) -> Option<usize> {
    let row = ((y - PADDING) / ROW_HEIGHT).floor();
    (y >= PADDING && row >= 0.0 && (row as usize) < rows).then_some(row as usize)
}

struct Fonts {
    primary: TextFormat,
    secondary: TextFormat,
    letter: TextFormat,
}

pub struct SuggestionPopup {
    hwnd: HWND,
    canvas: Canvas,
    fonts: Fonts,
    /// Decoded site icons by host (`None`: undecodable); kept while the popup is open.
    icons: HashMap<String, Option<Image>>,
    rows: Vec<Suggestion>,
    selected: usize,
    hover: Option<usize>,
    visible: bool,
    /// DIP width, for painting.
    width: f32,
}

impl SuggestionPopup {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let canvas = Canvas::new(hwnd)?;
        let fonts = Fonts {
            primary: canvas.text_format(
                font::TEXT,
                font::ADDRESS,
                Weight::Regular,
                Align::Leading,
            )?,
            secondary: canvas.text_format(
                font::TEXT,
                font::TAB,
                Weight::Regular,
                Align::Leading,
            )?,
            letter: canvas.text_format(font::TEXT, 10.0, Weight::Semibold, Align::Center)?,
        };
        Ok(Self {
            hwnd,
            canvas,
            fonts,
            icons: HashMap::new(),
            rows: Vec::new(),
            selected: 0,
            hover: None,
            visible: false,
            width: 0.0,
        })
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn rows(&self) -> &[Suggestion] {
        &self.rows
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// New rows (the first selected) and the PNG icons of their sites.
    pub fn set_rows(&mut self, rows: Vec<Suggestion>, icons: &[(String, Vec<u8>)]) {
        for (host, png) in icons {
            if !self.icons.contains_key(host) {
                let image = self.canvas.decode_image(png);
                self.icons.insert(host.clone(), image);
            }
        }
        self.rows = rows;
        self.selected = 0;
        self.hover = None;
        window::invalidate(self.hwnd, None);
    }

    pub fn select(&mut self, row: usize) {
        if row < self.rows.len() && row != self.selected {
            self.selected = row;
            window::invalidate(self.hwnd, None);
        }
    }

    pub fn set_hover(&mut self, row: Option<usize>) {
        if row != self.hover {
            self.hover = row;
            window::invalidate(self.hwnd, None);
        }
    }

    /// Shows the popup under `pill` (client DIPs of `owner`), as wide as the pill.
    pub fn show(&mut self, owner: HWND, pill: RectF, dpi: u32) {
        if self.rows.is_empty() {
            self.hide();
            return;
        }
        let s = dpi as f32 / 96.0;
        let (x, y) = window::client_to_screen(
            owner,
            (
                (pill.x * s).round() as i32,
                ((pill.y + pill.height + GAP) * s).round() as i32,
            ),
        );
        let r = Rect {
            x,
            y,
            width: (pill.width * s).round() as i32,
            height: (height(self.rows.len()) * s).round() as i32,
        };
        self.width = pill.width;
        window::show_popup(self.hwnd, r);
        self.canvas.resize();
        self.canvas.set_dpi(dpi);
        self.visible = true;
        window::invalidate(self.hwnd, None);
    }

    pub fn hide(&mut self) {
        if self.visible {
            window::hide(self.hwnd);
            self.visible = false;
        }
        self.hover = None;
        // Icons are cheap to decode again; don't keep them while closed.
        self.icons.clear();
    }

    pub fn paint(&mut self, dark: bool) -> Result<()> {
        let (rows, icons, fonts) = (&self.rows, &self.icons, &self.fonts);
        let (selected, hover, width) = (self.selected, self.hover, self.width);
        self.canvas.draw(|f| {
            let p = theme::palette(dark);
            f.clear(p.input);
            for (i, row) in rows.iter().enumerate() {
                let r = RectF::new(
                    PADDING,
                    PADDING + i as f32 * ROW_HEIGHT,
                    width - 2.0 * PADDING,
                    ROW_HEIGHT,
                );
                if i == selected {
                    f.fill_rounded(r, 8.0, p.accent_soft);
                } else if hover == Some(i) {
                    f.fill_rounded(r, 8.0, p.hover);
                }
                let icon = RectF::new(r.x + 12.0, r.y + (ROW_HEIGHT - ICON) / 2.0, ICON, ICON);
                match (row.kind, icons.get(&row.host)) {
                    (Kind::Search, _) => icons::draw(f, Icon::Search, icon, p.icon),
                    (_, Some(Some(image))) => f.image(image, icon, 1.0),
                    _ => {
                        let letter = row
                            .host
                            .trim_start_matches("www.")
                            .chars()
                            .next()
                            .map(|c| c.to_uppercase().to_string())
                            .unwrap_or_else(|| "•".into());
                        f.fill_rounded(icon, 4.0, p.chip);
                        f.text(&letter, &fonts.letter, icon, p.text_secondary);
                    }
                }
                // Bookmarks end with a filled star, as in the address bar.
                let mut right = r.x + r.width - 12.0;
                if row.kind == Kind::Bookmark {
                    let star =
                        RectF::new(right - STAR, r.y + (ROW_HEIGHT - STAR) / 2.0, STAR, STAR);
                    icons::draw(f, Icon::StarFilled, star, p.accent);
                    right = star.x - 8.0;
                }
                let x = icon.x + ICON + 12.0;
                let avail = (right - x).max(0.0);
                let secondary_room = if row.secondary.is_empty() {
                    0.0
                } else {
                    avail * 0.35
                };
                let primary_w = f
                    .measure(&row.primary, &fonts.primary)
                    .min(avail - secondary_room);
                f.text(
                    &row.primary,
                    &fonts.primary,
                    RectF::new(x, r.y, primary_w, ROW_HEIGHT),
                    p.text_primary,
                );
                if !row.secondary.is_empty() {
                    let sx = x + primary_w + 10.0;
                    let color = match row.kind {
                        Kind::Tab(_) => p.accent,
                        _ => p.text_secondary,
                    };
                    let text = RectF::new(sx, r.y, (right - sx).max(0.0), ROW_HEIGHT);
                    f.text(&row.secondary, &fonts.secondary, text, color);
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_hit_inside_the_padding_only() {
        assert_eq!(height(3), 3.0 * ROW_HEIGHT + 12.0);
        assert_eq!(row_at(2.0, 3), None);
        assert_eq!(row_at(PADDING + 1.0, 3), Some(0));
        assert_eq!(row_at(PADDING + ROW_HEIGHT * 2.5, 3), Some(2));
        assert_eq!(row_at(PADDING + ROW_HEIGHT * 3.0 + 1.0, 3), None);
    }
}
