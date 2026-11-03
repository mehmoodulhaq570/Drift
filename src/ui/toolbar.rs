//! Toolbar layout (back, forward, reload/stop, address pill, menu), in DIPs. Pure.

use super::theme::size;
use crate::models::RectF;

const EDGE: f32 = 8.0;
const BUTTON_GAP: f32 = 4.0;
/// Breathing room between the buttons and the address pill.
const PILL_MARGIN: f32 = 24.0;
const PILL_ICON_X: f32 = 12.0;
const EDIT_HEIGHT: f32 = 20.0;
const EDIT_RIGHT_PADDING: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarLayout {
    pub back: RectF,
    pub forward: RectF,
    pub reload: RectF,
    pub menu: RectF,
    /// The address pill.
    pub address: RectF,
    /// Security or search icon inside the pill.
    pub address_icon: RectF,
    /// Where the native text field sits while editing.
    pub edit: RectF,
}

/// Lays out the toolbar row for a window `width` DIPs wide.
pub fn layout(width: f32) -> ToolbarLayout {
    let top = size::TITLEBAR + (size::TOOLBAR - size::TOOLBAR_BUTTON) / 2.0;
    let button = |x: f32| RectF::new(x, top, size::TOOLBAR_BUTTON, size::TOOLBAR_BUTTON);
    let step = size::TOOLBAR_BUTTON + BUTTON_GAP;
    let (back, forward, reload) = (button(EDGE), button(EDGE + step), button(EDGE + 2.0 * step));
    let menu = button((width - EDGE - size::TOOLBAR_BUTTON).max(reload.right() + BUTTON_GAP));

    // Centered in the window, capped at the maximum width, never over the buttons.
    let left = reload.right() + PILL_MARGIN;
    let right = menu.x - PILL_MARGIN;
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
    let edit_x = address_icon.right() + 8.0;
    let edit = RectF::new(
        edit_x,
        mid - EDIT_HEIGHT / 2.0,
        (address.right() - EDIT_RIGHT_PADDING - edit_x).max(0.0),
        EDIT_HEIGHT,
    );
    ToolbarLayout {
        back,
        forward,
        reload,
        menu,
        address,
        address_icon,
        edit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_centered_pill_at_1280() {
        let t = layout(1280.0);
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
        let t = layout(600.0);
        assert!(t.address.x >= t.reload.right() + PILL_MARGIN);
        assert!(t.address.right() <= t.menu.x - PILL_MARGIN + 0.01);
        assert!(t.address.width < size::ADDRESS_MAX_W);
    }

    #[test]
    fn edit_field_sits_inside_the_pill_after_the_icon() {
        let t = layout(1280.0);
        assert!(t.edit.x > t.address_icon.right());
        assert!(t.edit.right() < t.address.right());
        assert!(t.edit.y > t.address.y && t.edit.bottom() < t.address.bottom());
    }

    #[test]
    fn tiny_window_never_goes_negative() {
        let t = layout(50.0);
        assert!(t.address.width >= 0.0 && t.edit.width >= 0.0);
    }
}
