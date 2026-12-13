//! Toolbar layout (back, forward, reload/stop, address pill, downloads, menu), in DIPs. Pure.

use super::theme::size;
use crate::models::RectF;

const EDGE: f32 = 8.0;
const BUTTON_GAP: f32 = 4.0;
/// Breathing room between the buttons and the address pill.
const PILL_MARGIN: f32 = 24.0;
const PILL_ICON_X: f32 = 12.0;
const EDIT_HEIGHT: f32 = 20.0;
const EDIT_RIGHT_PADDING: f32 = 14.0;
/// The "N sleeping" pill (tokens.md §8, Memory pill), left of the menu button.
const MEMORY_PILL_W: f32 = 100.0;
const MEMORY_PILL_H: f32 = 30.0;
/// The star button at the right end of the address pill (mockup: 28 dip round button).
const STAR: f32 = 28.0;
const STAR_RIGHT: f32 = 4.0;
/// "125%" left of the star while the page is zoomed; a click resets it.
const ZOOM_W: f32 = 52.0;
const ZOOM_GAP: f32 = 2.0;
/// The lock (or warning) at the start of the site chip: shows the site's info and permissions.
const SITE_W: f32 = 30.0;
const SITE_H: f32 = 26.0;
const SITE_LEFT: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarLayout {
    pub back: RectF,
    pub forward: RectF,
    pub reload: RectF,
    pub menu: RectF,
    /// The downloads button, once something was downloaded in this run.
    pub downloads: Option<RectF>,
    /// "N sleeping", shown only while tabs sleep.
    pub memory_pill: Option<RectF>,
    /// The address pill.
    pub address: RectF,
    /// Security or search icon inside the pill.
    pub address_icon: RectF,
    /// The button around the security icon at the start of the site chip.
    pub site: RectF,
    /// Where the native text field sits while editing.
    pub edit: RectF,
    /// The star button inside the pill. Its space is kept even when the page can't be
    /// bookmarked, so the text field doesn't change width between pages.
    pub star: RectF,
    /// The zoom chip, while the page isn't at 100 %.
    pub zoom: Option<RectF>,
}

/// Lays out the toolbar row for a window `width` DIPs wide, with room for the memory pill when
/// `memory_pill` (some tabs are sleeping), for the zoom chip when `zoom` (the page is zoomed) and
/// for the downloads button when `downloads`.
pub fn layout(width: f32, memory_pill: bool, zoom: bool, downloads: bool) -> ToolbarLayout {
    let top = size::TITLEBAR + (size::TOOLBAR - size::TOOLBAR_BUTTON) / 2.0;
    let button = |x: f32| RectF::new(x, top, size::TOOLBAR_BUTTON, size::TOOLBAR_BUTTON);
    let step = size::TOOLBAR_BUTTON + BUTTON_GAP;
    let (back, forward, reload) = (button(EDGE), button(EDGE + step), button(EDGE + 2.0 * step));
    let menu = button((width - EDGE - size::TOOLBAR_BUTTON).max(reload.right() + BUTTON_GAP));
    let downloads = downloads.then(|| button((menu.x - step).max(reload.right() + BUTTON_GAP)));
    let right_buttons = downloads.map_or(menu.x, |d| d.x);

    // Centered in the window, capped at the maximum width, never over the buttons.
    let left = reload.right() + PILL_MARGIN;
    let memory_pill = memory_pill.then(|| {
        RectF::new(
            right_buttons - BUTTON_GAP - MEMORY_PILL_W,
            size::TITLEBAR + (size::TOOLBAR - MEMORY_PILL_H) / 2.0,
            MEMORY_PILL_W,
            MEMORY_PILL_H,
        )
    });
    let right = memory_pill.map_or(right_buttons, |p| p.x) - PILL_MARGIN;
    let pill_w = (right - left).clamp(0.0, size::ADDRESS_MAX_W);
    let pill_x = ((width - pill_w) / 2.0).clamp(left, (right - pill_w).max(left));
    let pill_y = size::TITLEBAR + (size::TOOLBAR - size::ADDRESS_HEIGHT) / 2.0;
    let address = RectF::new(pill_x, pill_y, pill_w, size::ADDRESS_HEIGHT);

    let mid = pill_y + size::ADDRESS_HEIGHT / 2.0;
    let address_icon = RectF::new(
        pill_x + PILL_ICON_X,
        mid - size::GLYPH / 2.0,
        size::GLYPH,
        size::GLYPH,
    );
    let star = RectF::new(
        (address.right() - STAR_RIGHT - STAR).max(pill_x),
        mid - STAR / 2.0,
        STAR.min(pill_w),
        STAR,
    );
    let site = RectF::new(
        pill_x + SITE_LEFT,
        mid - SITE_H / 2.0,
        SITE_W.min(pill_w),
        SITE_H,
    );
    let edit_x = address_icon.right() + 8.0;
    let zoom = zoom.then(|| {
        let x = (star.x - ZOOM_GAP - ZOOM_W).max(edit_x);
        RectF::new(x, mid - STAR / 2.0, (star.x - ZOOM_GAP - x).max(0.0), STAR)
    });
    let edit = RectF::new(
        edit_x,
        mid - EDIT_HEIGHT / 2.0,
        (zoom.map_or(star.x, |z| z.x) - EDIT_RIGHT_PADDING / 2.0 - edit_x).max(0.0),
        EDIT_HEIGHT,
    );
    ToolbarLayout {
        back,
        forward,
        reload,
        menu,
        downloads,
        memory_pill,
        address,
        address_icon,
        site,
        edit,
        star,
        zoom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_centered_pill_at_1280() {
        let t = layout(1280.0, false, false, false);
        assert_eq!(t.back, RectF::new(8.0, 50.0, 36.0, 36.0));
        assert_eq!(t.forward.x, 48.0);
        assert_eq!(t.reload.x, 88.0);
        assert_eq!(t.menu.right(), 1272.0);
        assert_eq!(t.address.width, size::ADDRESS_MAX_W);
        assert_eq!(t.address.x, (1280.0 - 760.0) / 2.0);
        assert_eq!(t.address.y, 50.0);
    }

    #[test]
    fn narrow_window_shrinks_the_pill_between_the_buttons() {
        let t = layout(600.0, false, false, false);
        assert!(t.address.x >= t.reload.right() + PILL_MARGIN);
        assert!(t.address.right() <= t.menu.x - PILL_MARGIN + 0.01);
        assert!(t.address.width < size::ADDRESS_MAX_W);
    }

    #[test]
    fn edit_field_sits_inside_the_pill_after_the_icon() {
        let t = layout(1280.0, false, false, false);
        assert!(t.edit.x > t.address_icon.right());
        assert!(t.edit.right() < t.address.right());
        assert!(t.edit.y > t.address.y && t.edit.bottom() < t.address.bottom());
    }

    #[test]
    fn the_zoom_chip_sits_left_of_the_star_and_narrows_the_field() {
        let plain = layout(1280.0, false, false, false);
        let zoomed = layout(1280.0, false, true, false);
        assert_eq!(plain.zoom, None);
        let chip = zoomed.zoom.unwrap();
        assert_eq!(chip.right(), zoomed.star.x - ZOOM_GAP);
        assert_eq!(chip.width, ZOOM_W);
        assert!(zoomed.edit.right() < chip.x);
        assert_eq!(plain.edit.width - zoomed.edit.width, ZOOM_W + ZOOM_GAP);
        // A pill too narrow for it never pushes the chip over the field's start.
        let tiny = layout(200.0, false, true, false);
        assert!(tiny.zoom.unwrap().x >= tiny.edit.x);
    }

    #[test]
    fn the_site_button_covers_the_security_icon() {
        let t = layout(1280.0, false, false, false);
        assert!(t.site.x <= t.address_icon.x && t.site.right() >= t.address_icon.right());
        assert!(t.site.y > t.address.y && t.site.bottom() < t.address.bottom());
        assert!(t.site.right() < t.star.x);
    }

    #[test]
    fn star_sits_at_the_right_end_of_the_pill_after_the_field() {
        let t = layout(1280.0, false, false, false);
        assert_eq!(t.star.right(), t.address.right() - STAR_RIGHT);
        assert!(t.star.x > t.edit.right());
        assert!(t.star.y > t.address.y && t.star.bottom() < t.address.bottom());
    }

    #[test]
    fn memory_pill_sits_left_of_the_menu_and_narrows_the_address() {
        let without = layout(1000.0, false, false, false);
        let with = layout(1000.0, true, false, false);
        assert_eq!(without.memory_pill, None);
        let pill = with.memory_pill.unwrap();
        assert!(pill.right() < with.menu.x);
        assert!(with.address.right() <= pill.x - PILL_MARGIN + 0.01);
        assert!(with.address.width < without.address.width);
    }

    #[test]
    fn downloads_button_sits_left_of_the_menu_before_the_memory_pill() {
        let t = layout(1000.0, true, false, true);
        let d = t.downloads.unwrap();
        assert_eq!(d.right() + BUTTON_GAP, t.menu.x);
        assert!(t.memory_pill.unwrap().right() < d.x);
        assert!(t.address.right() < t.memory_pill.unwrap().x);
        assert_eq!(layout(1000.0, true, false, false).downloads, None);
    }

    #[test]
    fn tiny_window_never_goes_negative() {
        let t = layout(50.0, true, false, false);
        assert!(t.address.width >= 0.0 && t.edit.width >= 0.0);
    }
}
