//! Paints the title bar (logo, tab pills, new-tab button, caption buttons) with Direct2D.
//! Repaints happen only on change; the loading spinner is the only animation.

use windows::{Win32::Foundation::HWND, core::Result};

use super::{
    tab_strip::{ChromeHit, StripLayout, TabSlot},
    theme::{self, Palette, font, radius},
};
use crate::{
    models::{Color, RectF, TabId},
    platform::{
        canvas::{Align, Canvas, Frame, PathOp, TextFormat, Weight},
        window::CaptionButton,
    },
};

/// Segoe Fluent Icons / MDL2 Assets code points.
mod glyph {
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const ADD: &str = "\u{E710}";
    pub const CANCEL: &str = "\u{E711}";
    /// Stand-in until favicons arrive.
    pub const GLOBE: &str = "\u{E774}";
}

/// What the title bar shows for one tab.
pub struct TabView<'a> {
    pub id: TabId,
    pub title: &'a str,
    pub loading: bool,
}

pub struct ChromeState<'a> {
    pub tabs: &'a [TabView<'a>],
    pub active: Option<TabId>,
    pub hover: Option<ChromeHit>,
    pub pressed: Option<ChromeHit>,
    pub window_active: bool,
    pub maximized: bool,
    pub dark: bool,
    pub mica: bool,
    /// Rotation of the loading spinner, in degrees.
    pub spinner_deg: f32,
}

struct Fonts {
    tab: TextFormat,
    tab_active: TextFormat,
    caption_icon: TextFormat,
    close_icon: TextFormat,
    add_icon: TextFormat,
    favicon: TextFormat,
}

pub struct ChromeRenderer {
    canvas: Canvas,
    fonts: Fonts,
}

impl ChromeRenderer {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let canvas = Canvas::new(hwnd)?;
        let fonts = Fonts {
            tab: canvas.text_format(font::TEXT, font::TAB, Weight::Regular, Align::Leading)?,
            tab_active: canvas.text_format(
                font::TEXT,
                font::TAB,
                Weight::Semibold,
                Align::Leading,
            )?,
            caption_icon: canvas.text_format(
                font::ICONS,
                font::CAPTION_ICON,
                Weight::Regular,
                Align::Center,
            )?,
            close_icon: canvas.text_format(font::ICONS, 9.0, Weight::Regular, Align::Center)?,
            add_icon: canvas.text_format(font::ICONS, 12.0, Weight::Regular, Align::Center)?,
            favicon: canvas.text_format(font::ICONS, 14.0, Weight::Regular, Align::Center)?,
        };
        Ok(Self { canvas, fonts })
    }

    pub fn resize(&mut self) {
        self.canvas.resize();
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.canvas.set_dpi(dpi);
    }

    pub fn paint(&mut self, layout: &StripLayout, state: &ChromeState) -> Result<()> {
        let fonts = &self.fonts;
        self.canvas.draw(|f| {
            let p = theme::palette(state.dark);
            f.clear(if state.mica {
                Color::TRANSPARENT
            } else {
                p.surface_base
            });
            // Inactive windows dim text and icons (tokens.md §2).
            let dim = if state.window_active {
                1.0
            } else {
                theme::INACTIVE_OPACITY
            };
            draw_logo(f, layout.logo, p);
            for slot in &layout.tabs {
                if let Some(tab) = state.tabs.iter().find(|t| t.id == slot.id) {
                    draw_tab(f, fonts, slot, tab, state, p, dim);
                }
            }
            draw_button_bg(f, layout.new_tab, ChromeHit::NewTab, state, p);
            f.text(
                glyph::ADD,
                &fonts.add_icon,
                layout.new_tab,
                p.icon.faded(dim),
            );
            for (button, rect) in layout.captions {
                draw_caption_button(f, fonts, button, rect, state, p, dim);
            }
        })
    }
}

/// D-Wake monogram (tokens.md §1), authored on a 32 × 32 grid.
fn draw_logo(f: &Frame, r: RectF, p: &Palette) {
    let s = r.width / 32.0;
    let at = |x: f32, y: f32| (r.x + x * s, r.y + y * s);
    f.fill_rounded(r, 9.0 * s, p.logo_tile);
    let white = Color::rgb(0xFFFFFF);
    let (x0, y0) = at(13.0, 8.5);
    let (x1, _) = at(16.5, 8.5);
    let (_, y1) = at(16.5, 23.5);
    let (x2, _) = at(13.0, 23.5);
    f.stroke_path(
        &[
            PathOp::Move(x0, y0),
            PathOp::Line(x1, y0),
            PathOp::Arc {
                x: x1,
                y: y1,
                radius: 7.5 * s,
                clockwise: true,
                large: false,
            },
            PathOp::Line(x2, y1),
            PathOp::Close,
        ],
        2.8 * s,
        white,
    );
    for (from, to) in [(6.0, 12.5), (4.5, 16.0), (6.0, 19.5)] {
        f.line(at(from, to), at(9.5, to), 2.0 * s, white.faded(0.6));
    }
}

fn draw_tab(
    f: &Frame,
    fonts: &Fonts,
    slot: &TabSlot,
    tab: &TabView,
    state: &ChromeState,
    p: &Palette,
    dim: f32,
) {
    let active = state.active == Some(tab.id);
    let hovered =
        matches!(state.hover, Some(ChromeHit::Tab(id) | ChromeHit::TabClose(id)) if id == tab.id);
    if active {
        // Pill with a soft 1 dip drop shadow and a hairline ring.
        let shadow = RectF {
            y: slot.rect.y + 1.0,
            ..slot.rect
        };
        f.fill_rounded(shadow, radius::TAB, p.tab_active_shadow);
        f.fill_rounded(slot.rect, radius::TAB, p.tab_active);
        f.stroke_rounded(slot.rect.inset(0.5), radius::TAB, 1.0, p.tab_active_ring);
    } else if hovered {
        f.fill_rounded(slot.rect, radius::TAB, p.tab_hover);
    }

    if tab.loading {
        let c = (
            slot.icon.x + slot.icon.width / 2.0,
            slot.icon.y + slot.icon.height / 2.0,
        );
        f.arc(c, 6.0, state.spinner_deg, 270.0, 2.0, p.accent.faded(dim));
    } else {
        let color = if active || hovered {
            p.icon
        } else {
            p.text_secondary
        };
        f.text(glyph::GLOBE, &fonts.favicon, slot.icon, color.faded(dim));
    }

    let (format, color) = if active {
        (&fonts.tab_active, p.text_primary)
    } else if hovered {
        (&fonts.tab, p.text_primary)
    } else {
        (&fonts.tab, p.text_secondary)
    };
    let show_close = active || hovered;
    let title_area = if show_close {
        slot.title
    } else {
        slot.title_wide
    };
    f.text(tab.title, format, title_area, color.faded(dim));

    if show_close {
        let target = ChromeHit::TabClose(tab.id);
        let close = slot.close.centered_square(16.0);
        if state.pressed == Some(target) {
            f.fill_rounded(close, 4.0, p.pressed);
        } else if state.hover == Some(target) {
            f.fill_rounded(close, 4.0, p.hover);
        }
        f.text(glyph::CANCEL, &fonts.close_icon, close, p.icon.faded(dim));
    }
}

fn draw_button_bg(f: &Frame, r: RectF, target: ChromeHit, state: &ChromeState, p: &Palette) {
    if state.pressed == Some(target) {
        f.fill_rounded(r, radius::BUTTON, p.pressed);
    } else if state.hover == Some(target) {
        f.fill_rounded(r, radius::BUTTON, p.hover);
    }
}

fn draw_caption_button(
    f: &Frame,
    fonts: &Fonts,
    button: CaptionButton,
    rect: RectF,
    state: &ChromeState,
    p: &Palette,
    dim: f32,
) {
    let target = ChromeHit::Caption(button);
    let (hovered, pressed) = (state.hover == Some(target), state.pressed == Some(target));
    let is_close = button == CaptionButton::Close;
    let background = match (hovered, pressed) {
        (_, true) if is_close => Some(p.danger.faded(0.9)),
        (true, _) if is_close => Some(p.danger),
        (_, true) => Some(p.pressed),
        (true, _) => Some(p.hover),
        _ => None,
    };
    if let Some(color) = background {
        f.fill_rect(rect, color);
    }
    let glyph = match button {
        CaptionButton::Minimize => glyph::MINIMIZE,
        CaptionButton::Maximize if state.maximized => glyph::RESTORE,
        CaptionButton::Maximize => glyph::MAXIMIZE,
        CaptionButton::Close => glyph::CLOSE,
    };
    let color = if is_close && background.is_some() {
        Color::rgb(0xFFFFFF)
    } else {
        p.icon.faded(dim)
    };
    f.text(glyph, &fonts.caption_icon, rect, color);
}
