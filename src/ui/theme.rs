//! Design tokens v2. Mirrors `docs/design/tokens.md` 1:1 — change both together.
//! All sizes are DIPs.

// The table is complete on purpose; tokens for later milestones (memory pill, new-tab tiles,
// sleeping tabs, motion) are not all read yet.
#![allow(dead_code)]

use crate::models::Color;

// §1 Brand
pub const BRAND_ACCENT: Color = Color::rgb(0x5B5BF0);
pub const BRAND_ACCENT_DARK_UI: Color = Color::rgb(0x8E8EFF);
pub const BRAND_ACCENT_DARK_TILE: Color = Color::rgb(0x7373F5);

/// §2 Semantic colors for one theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Behind tabs, toolbar and page card when Mica is unavailable.
    pub surface_base: Color,
    pub tab_active: Color,
    pub tab_active_shadow: Color,
    pub tab_active_ring: Color,
    pub tab_hover: Color,
    pub input: Color,
    pub input_ring: Color,
    pub chip: Color,
    pub page: Color,
    pub page_ring: Color,
    pub page_shadow: Color,
    pub tile: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_disabled: Color,
    pub icon: Color,
    pub hover: Color,
    pub pressed: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub accent_on_soft: Color,
    /// Logo tile fill.
    pub logo_tile: Color,
    pub sleeping: Color,
    /// Close-button hover.
    pub danger: Color,
    /// Inline error glyphs.
    pub danger_glyph: Color,
}

pub const LIGHT: Palette = Palette {
    surface_base: Color::rgb(0xECEEF1),
    tab_active: Color::rgb(0xFFFFFF),
    tab_active_shadow: Color::rgba(0x000000, 0.08),
    tab_active_ring: Color::rgba(0x000000, 0.04),
    tab_hover: Color::rgba(0x000000, 0.045),
    input: Color::rgb(0xFFFFFF),
    input_ring: Color::rgba(0x000000, 0.07),
    chip: Color::rgb(0xF0F1F3),
    page: Color::rgb(0xFFFFFF),
    page_ring: Color::rgba(0x000000, 0.06),
    page_shadow: Color::rgba(0x000000, 0.05),
    tile: Color::rgb(0xF1F2F4),
    text_primary: Color::rgb(0x16171A),
    text_secondary: Color::rgb(0x5A5E66),
    text_disabled: Color::rgb(0xA7AAB0),
    icon: Color::rgb(0x2A2C31),
    hover: Color::rgba(0x000000, 0.06),
    pressed: Color::rgba(0x000000, 0.035),
    accent: BRAND_ACCENT,
    accent_soft: Color::rgb(0xECECFE),
    accent_on_soft: Color::rgb(0x3D3DC4),
    logo_tile: BRAND_ACCENT,
    sleeping: Color::rgb(0x7A7F88),
    danger: Color::rgb(0xC42B1C),
    danger_glyph: Color::rgb(0xC42B1C),
};

pub const DARK: Palette = Palette {
    surface_base: Color::rgb(0x1C1D20),
    tab_active: Color::rgb(0x2E3036),
    tab_active_shadow: Color::rgba(0x000000, 0.40),
    tab_active_ring: Color::rgba(0xFFFFFF, 0.05),
    tab_hover: Color::rgba(0xFFFFFF, 0.05),
    input: Color::rgb(0x2A2C31),
    input_ring: Color::rgba(0xFFFFFF, 0.07),
    chip: Color::rgb(0x363940),
    page: Color::rgb(0x16171A),
    page_ring: Color::rgba(0xFFFFFF, 0.06),
    page_shadow: Color::rgba(0x000000, 0.35),
    tile: Color::rgb(0x24262B),
    text_primary: Color::rgb(0xF3F4F6),
    text_secondary: Color::rgb(0xA6ABB3),
    text_disabled: Color::rgb(0x5E626A),
    icon: Color::rgb(0xE4E6EA),
    hover: Color::rgba(0xFFFFFF, 0.08),
    pressed: Color::rgba(0xFFFFFF, 0.05),
    accent: BRAND_ACCENT_DARK_UI,
    accent_soft: Color::rgba(0x8E8EFF, 0.16),
    accent_on_soft: Color::rgb(0xB9B9FF),
    logo_tile: BRAND_ACCENT_DARK_TILE,
    sleeping: Color::rgb(0x8D929B),
    danger: Color::rgb(0xC42B1C),
    danger_glyph: Color::rgb(0xFF6B5B),
};

pub fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

/// Inactive window: `text.*` and `icon.*` drop to this fraction of their opacity.
pub const INACTIVE_OPACITY: f32 = 0.45;

/// §3 Typography.
pub mod font {
    /// Preferred family first; Windows 10 falls back to Segoe UI.
    pub const TEXT: &[&str] = &["Segoe UI Variable Text", "Segoe UI"];
    pub const DISPLAY: &[&str] = &["Segoe UI Variable Display", "Segoe UI"];
    pub const ICONS: &[&str] = &["Segoe Fluent Icons", "Segoe MDL2 Assets"];

    pub const CAPTION: f32 = 11.0;
    pub const TAB: f32 = 12.0;
    pub const CHIP: f32 = 13.0;
    pub const MEMORY_PILL: f32 = 12.0;
    pub const ADDRESS: f32 = 14.0;
    pub const DISPLAY_SIZE: f32 = 30.0;
    pub const CAPTION_ICON: f32 = 10.0;
}

/// §4 Layout, size, radius.
pub mod size {
    pub const SPACE: [f32; 8] = [4.0, 8.0, 12.0, 16.0, 20.0, 24.0, 32.0, 40.0];

    pub const TITLEBAR: f32 = 44.0;
    pub const TOOLBAR: f32 = 48.0;
    /// Title bar + toolbar.
    pub const CHROME: f32 = TITLEBAR + TOOLBAR;
    pub const PAGE_INSET: f32 = 8.0;
    pub const PROGRESS: f32 = 2.0;
    pub const CAPTION_BUTTON_W: f32 = 46.0;
    pub const CAPTION_BUTTON_H: f32 = 40.0;
    pub const TOOLBAR_BUTTON: f32 = 36.0;
    pub const GLYPH: f32 = 16.0;
    pub const TAB_HEIGHT: f32 = 32.0;
    pub const TAB_MIN_W: f32 = 72.0;
    pub const TAB_IDEAL_W: f32 = 220.0;
    pub const TAB_PINNED_W: f32 = 40.0;
    pub const ADDRESS_HEIGHT: f32 = 36.0;
    pub const ADDRESS_MAX_W: f32 = 760.0;
    /// The bookmarks bar row, under the toolbar when shown.
    pub const BOOKMARK_BAR: f32 = 32.0;
}

pub mod radius {
    pub const TAB: f32 = 10.0;
    pub const BUTTON: f32 = 10.0;
    pub const ADDRESS: f32 = 18.0;
    pub const PAGE: f32 = 12.0;
    pub const FLYOUT: f32 = 12.0;
}

/// §5 Motion, in milliseconds.
pub mod motion {
    pub const FAST: u32 = 83;
    pub const NORMAL: u32 = 167;
    pub const SLOW: u32 = 250;
    pub const PROGRESS_SWEEP: u32 = 1_200;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_height_matches_spec() {
        // tokens.md §4: "Total chrome height: 92 dip".
        assert_eq!(size::CHROME, 92.0);
    }

    #[test]
    fn accent_matches_brand() {
        assert_eq!(LIGHT.accent, Color::rgb(0x5B5BF0));
        assert_eq!(DARK.accent, Color::rgb(0x8E8EFF));
    }
}
