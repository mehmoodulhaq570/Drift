//! The popup under the site chip in the address pill (ADR 0015): a site's permission prompt
//! ("a.test wants to … Block / Allow"), or the site's info after a click on the lock, with its
//! permissions. Drawn with Direct2D like the downloads flyout; it never takes the keyboard and
//! the app decides what a click does. Layout and hit testing are pure. After a crash it shows a
//! short note instead, with Restore when the tabs weren't restored (ADR 0019).

use windows::{Win32::Foundation::HWND, core::Result};

use super::{
    icons::{self, Icon},
    theme::{self, font},
};
use crate::{
    models::{PermissionKind, PermissionState, Rect, RectF},
    platform::{
        canvas::{Align, Canvas, TextFormat, Weight},
        window,
    },
};

pub const WIDTH: f32 = 340.0;
const PADDING: f32 = 16.0;
const HEADER: f32 = 44.0;
const LINE: f32 = 24.0;
const BUTTON_H: f32 = 32.0;
const BUTTON_W: f32 = 88.0;
const BUTTON_GAP: f32 = 8.0;
const CLOSE: f32 = 28.0;
const ROW: f32 = 40.0;
const SEGMENT_W: f32 = 56.0;
const SEGMENT_H: f32 = 26.0;
const FOOTER: f32 = 44.0;
/// Gap between the address pill and the popup.
const GAP: f32 = 6.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// A site asks for permissions.
    Prompt {
        /// The site as shown: `meet.example.com`, `http://a.test:8080`.
        site: String,
        kinds: Vec<PermissionKind>,
    },
    /// The site's info (a click on the lock).
    Info {
        site: String,
        secure: bool,
        permissions: Vec<(PermissionKind, PermissionState)>,
    },
    /// Drift didn't close properly last time.
    Crash {
        /// The tabs weren't restored: a Restore button.
        offer_restore: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupHit {
    Close,
    Allow,
    Block,
    /// A permission's Allow or Block segment in the site info.
    Set(PermissionKind, PermissionState),
    /// The × after a permission: ask again.
    Forget(PermissionKind),
    ResetAll,
    Settings,
    /// Restore in the crash note.
    Restore,
}

pub fn height(content: &Content) -> f32 {
    match content {
        Content::Prompt { kinds, .. } => {
            HEADER + kinds.len() as f32 * LINE + 16.0 + BUTTON_H + PADDING
        }
        Content::Info { permissions, .. } => {
            HEADER + LINE + 8.0 + permissions.len().max(1) as f32 * ROW + FOOTER
        }
        Content::Crash { offer_restore } => {
            HEADER + LINE + if *offer_restore { 16.0 + BUTTON_H } else { 0.0 } + PADDING
        }
    }
}

/// Restore, at the bottom right of the crash note.
fn restore_button() -> RectF {
    let y = HEADER + LINE + 16.0;
    RectF::new(WIDTH - PADDING - BUTTON_W, y, BUTTON_W, BUTTON_H)
}

fn close_rect() -> RectF {
    RectF::new(
        WIDTH - 10.0 - CLOSE,
        (HEADER - CLOSE) / 2.0 + 4.0,
        CLOSE,
        CLOSE,
    )
}

/// Block, then Allow, at the bottom right of a prompt.
fn prompt_buttons(kinds: usize) -> (RectF, RectF) {
    let y = HEADER + kinds as f32 * LINE + 16.0;
    let allow = RectF::new(WIDTH - PADDING - BUTTON_W, y, BUTTON_W, BUTTON_H);
    let block = RectF::new(allow.x - BUTTON_GAP - BUTTON_W, y, BUTTON_W, BUTTON_H);
    (block, allow)
}

fn row_rect(i: usize) -> RectF {
    RectF::new(
        PADDING,
        HEADER + LINE + 8.0 + i as f32 * ROW,
        WIDTH - 2.0 * PADDING,
        ROW,
    )
}

/// The Allow and Block segments and the × of a permission row.
fn row_controls(row: RectF) -> (RectF, RectF, RectF) {
    let y = row.y + (ROW - SEGMENT_H) / 2.0;
    let forget = RectF::new(row.right() - SEGMENT_H, y, SEGMENT_H, SEGMENT_H);
    let block = RectF::new(forget.x - 6.0 - SEGMENT_W, y, SEGMENT_W, SEGMENT_H);
    let allow = RectF::new(block.x - SEGMENT_W, y, SEGMENT_W, SEGMENT_H);
    (allow, block, forget)
}

/// "Reset permissions" (only with permissions) and "Site settings".
fn footer_links(rows: usize) -> (RectF, RectF) {
    let y = HEADER + LINE + 8.0 + rows.max(1) as f32 * ROW + 6.0;
    let reset = RectF::new(PADDING - 8.0, y, 140.0, 32.0);
    let settings = RectF::new(WIDTH - PADDING + 8.0 - 110.0, y, 110.0, 32.0);
    (reset, settings)
}

/// What is under (x, y), in DIPs from the popup's top left.
pub fn hit(content: &Content, x: f32, y: f32) -> Option<PopupHit> {
    if close_rect().contains(x, y) {
        return Some(PopupHit::Close);
    }
    match content {
        Content::Crash { offer_restore } => {
            (*offer_restore && restore_button().contains(x, y)).then_some(PopupHit::Restore)
        }
        Content::Prompt { kinds, .. } => {
            let (block, allow) = prompt_buttons(kinds.len());
            if allow.contains(x, y) {
                Some(PopupHit::Allow)
            } else if block.contains(x, y) {
                Some(PopupHit::Block)
            } else {
                None
            }
        }
        Content::Info { permissions, .. } => {
            for (i, &(kind, _)) in permissions.iter().enumerate() {
                let (allow, block, forget) = row_controls(row_rect(i));
                if allow.contains(x, y) {
                    return Some(PopupHit::Set(kind, PermissionState::Allow));
                }
                if block.contains(x, y) {
                    return Some(PopupHit::Set(kind, PermissionState::Block));
                }
                if forget.contains(x, y) {
                    return Some(PopupHit::Forget(kind));
                }
            }
            let (reset, settings) = footer_links(permissions.len());
            if !permissions.is_empty() && reset.contains(x, y) {
                Some(PopupHit::ResetAll)
            } else if settings.contains(x, y) {
                Some(PopupHit::Settings)
            } else {
                None
            }
        }
    }
}

struct Fonts {
    title: TextFormat,
    text: TextFormat,
    small: TextFormat,
    button: TextFormat,
    link: TextFormat,
}

pub struct SitePopup {
    hwnd: HWND,
    canvas: Canvas,
    fonts: Fonts,
    content: Option<Content>,
    hover: Option<PopupHit>,
    /// Where it is shown (screen pixels).
    placed: Rect,
}

impl SitePopup {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let canvas = Canvas::new(hwnd)?;
        let fonts = Fonts {
            title: canvas.text_format(font::TEXT, 14.0, Weight::Semibold, Align::Leading)?,
            text: canvas.text_format(font::TEXT, font::CHIP, Weight::Regular, Align::Leading)?,
            small: canvas.text_format(font::TEXT, 12.0, Weight::Regular, Align::Leading)?,
            button: canvas.text_format(font::TEXT, font::CHIP, Weight::Semibold, Align::Center)?,
            link: canvas.text_format(font::TEXT, font::TAB, Weight::Semibold, Align::Center)?,
        };
        Ok(Self {
            hwnd,
            canvas,
            fonts,
            content: None,
            hover: None,
            placed: Rect::default(),
        })
    }

    pub fn content(&self) -> Option<&Content> {
        self.content.as_ref()
    }

    /// Shows `content` under the address pill (`pill`, client DIPs of `owner`), or hides the
    /// popup for `None`. Nothing happens if it already shows that there.
    pub fn show(&mut self, owner: HWND, content: Option<Content>, pill: RectF, dpi: u32) {
        let Some(content) = content else {
            if self.content.take().is_some() {
                window::hide(self.hwnd);
            }
            self.hover = None;
            return;
        };
        let s = dpi as f32 / 96.0;
        let (x, y) = window::client_to_screen(
            owner,
            (
                (pill.x * s).round() as i32,
                ((pill.bottom() + GAP) * s).round() as i32,
            ),
        );
        let r = Rect {
            x,
            y,
            width: (WIDTH * s).round() as i32,
            height: (height(&content) * s).round() as i32,
        };
        if self.content.as_ref() == Some(&content) && self.placed == r {
            return;
        }
        if self.content.as_ref() != Some(&content) {
            self.hover = None;
        }
        window::show_popup(self.hwnd, r);
        self.placed = r;
        self.content = Some(content);
        self.canvas.resize();
        self.canvas.set_dpi(dpi);
        window::invalidate(self.hwnd, None);
    }

    pub fn set_hover(&mut self, hover: Option<PopupHit>) {
        if hover != self.hover {
            self.hover = hover;
            window::invalidate(self.hwnd, None);
        }
    }

    pub fn paint(&mut self, dark: bool) -> Result<()> {
        let Some(content) = &self.content else {
            return Ok(());
        };
        let (fonts, hover) = (&self.fonts, self.hover);
        self.canvas.draw(|f| {
            let p = theme::palette(dark);
            f.clear(p.input);
            let close = close_rect();
            if hover == Some(PopupHit::Close) {
                f.fill_rounded(close, CLOSE / 2.0, p.hover);
            }
            icons::draw(f, Icon::Close, close.inset(8.0), p.icon);
            let title = RectF::new(PADDING, 8.0, close.x - PADDING - 4.0, HEADER - 8.0);
            match content {
                Content::Crash { offer_restore } => {
                    f.text(
                        "Drift didn't close properly",
                        &fonts.title,
                        title,
                        p.text_primary,
                    );
                    let line = if *offer_restore {
                        "Restore the tabs you had open?"
                    } else {
                        "Your tabs have been restored."
                    };
                    f.text(
                        line,
                        &fonts.text,
                        RectF::new(PADDING, HEADER, WIDTH - 2.0 * PADDING, LINE),
                        p.text_secondary,
                    );
                    if *offer_restore {
                        let restore = restore_button();
                        f.fill_rounded(restore, BUTTON_H / 2.0, p.accent);
                        if hover == Some(PopupHit::Restore) {
                            f.fill_rounded(restore, BUTTON_H / 2.0, p.hover);
                        }
                        f.text("Restore", &fonts.button, restore, p.input);
                    }
                }
                Content::Prompt { site, kinds } => {
                    f.text(
                        &format!("{site} wants to"),
                        &fonts.title,
                        title,
                        p.text_primary,
                    );
                    for (i, kind) in kinds.iter().enumerate() {
                        let y = HEADER + i as f32 * LINE;
                        f.fill_circle((PADDING + 4.0, y + LINE / 2.0), 2.0, p.text_secondary);
                        f.text(
                            kind.request(),
                            &fonts.text,
                            RectF::new(PADDING + 14.0, y, WIDTH - 2.0 * PADDING - 14.0, LINE),
                            p.text_primary,
                        );
                    }
                    let (block, allow) = prompt_buttons(kinds.len());
                    let block_bg = if hover == Some(PopupHit::Block) {
                        p.hover
                    } else {
                        p.chip
                    };
                    f.fill_rounded(block, BUTTON_H / 2.0, block_bg);
                    f.text("Block", &fonts.button, block, p.text_primary);
                    f.fill_rounded(allow, BUTTON_H / 2.0, p.accent);
                    if hover == Some(PopupHit::Allow) {
                        f.fill_rounded(allow, BUTTON_H / 2.0, p.hover);
                    }
                    // The popup's own background reads on the accent in both themes.
                    f.text("Allow", &fonts.button, allow, p.input);
                }
                Content::Info {
                    site,
                    secure,
                    permissions,
                } => {
                    f.text(site, &fonts.title, title, p.text_primary);
                    let (icon, color, line) = if *secure {
                        (Icon::Lock, p.icon, "Connection is secure")
                    } else {
                        (Icon::Warning, p.danger_glyph, "Connection is not secure")
                    };
                    icons::draw(
                        f,
                        icon,
                        RectF::new(PADDING, HEADER + 5.0, 14.0, 14.0),
                        color,
                    );
                    f.text(
                        line,
                        &fonts.small,
                        RectF::new(PADDING + 22.0, HEADER, WIDTH - 2.0 * PADDING, LINE),
                        p.text_secondary,
                    );
                    let top = HEADER + LINE + 4.0;
                    f.line((PADDING, top), (WIDTH - PADDING, top), 1.0, p.input_ring);
                    if permissions.is_empty() {
                        f.text(
                            "This site has no permissions set",
                            &fonts.small,
                            row_rect(0),
                            p.text_secondary,
                        );
                    }
                    for (i, &(kind, state)) in permissions.iter().enumerate() {
                        let row = row_rect(i);
                        let (allow, block, forget) = row_controls(row);
                        f.text(
                            kind.name(),
                            &fonts.text,
                            RectF::new(row.x, row.y, allow.x - row.x - 8.0, ROW),
                            p.text_primary,
                        );
                        let both = RectF::new(allow.x, allow.y, 2.0 * SEGMENT_W, SEGMENT_H);
                        f.fill_rounded(both, SEGMENT_H / 2.0, p.chip);
                        for (r, s, label) in [
                            (allow, PermissionState::Allow, "Allow"),
                            (block, PermissionState::Block, "Block"),
                        ] {
                            let target = Some(PopupHit::Set(kind, s));
                            if state == s {
                                f.fill_rounded(r, SEGMENT_H / 2.0, p.accent_soft);
                                f.text(label, &fonts.link, r, p.accent_on_soft);
                            } else {
                                if hover == target {
                                    f.fill_rounded(r, SEGMENT_H / 2.0, p.hover);
                                }
                                f.text(label, &fonts.link, r, p.text_secondary);
                            }
                        }
                        if hover == Some(PopupHit::Forget(kind)) {
                            f.fill_rounded(forget, SEGMENT_H / 2.0, p.hover);
                        }
                        icons::draw(f, Icon::Close, forget.inset(7.0), p.icon);
                    }
                    let (reset, settings) = footer_links(permissions.len());
                    let bottom = reset.y - 6.0;
                    f.line(
                        (PADDING, bottom),
                        (WIDTH - PADDING, bottom),
                        1.0,
                        p.input_ring,
                    );
                    if !permissions.is_empty() {
                        if hover == Some(PopupHit::ResetAll) {
                            f.fill_rounded(reset, 8.0, p.hover);
                        }
                        f.text("Reset permissions", &fonts.link, reset, p.accent);
                    }
                    if hover == Some(PopupHit::Settings) {
                        f.fill_rounded(settings, 8.0, p.hover);
                    }
                    f.text("Site settings", &fonts.link, settings, p.accent);
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn center(r: RectF) -> (f32, f32) {
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    #[test]
    fn prompt_buttons_are_hit_and_fit() {
        let content = Content::Prompt {
            site: "a.test".into(),
            kinds: vec![PermissionKind::Camera, PermissionKind::Microphone],
        };
        let (block, allow) = prompt_buttons(2);
        assert!(block.right() < allow.x);
        assert!(allow.bottom() < height(&content));
        let (x, y) = center(allow);
        assert_eq!(hit(&content, x, y), Some(PopupHit::Allow));
        let (x, y) = center(block);
        assert_eq!(hit(&content, x, y), Some(PopupHit::Block));
        let (x, y) = center(close_rect());
        assert_eq!(hit(&content, x, y), Some(PopupHit::Close));
        assert_eq!(hit(&content, 20.0, HEADER + 5.0), None);
    }

    #[test]
    fn crash_note_has_restore_only_when_offered() {
        let offer = Content::Crash {
            offer_restore: true,
        };
        let restore = restore_button();
        assert!(restore.bottom() < height(&offer));
        let (x, y) = center(restore);
        assert_eq!(hit(&offer, x, y), Some(PopupHit::Restore));
        let (x, y) = center(close_rect());
        assert_eq!(hit(&offer, x, y), Some(PopupHit::Close));
        let note = Content::Crash {
            offer_restore: false,
        };
        assert!(height(&note) <= restore.y);
        let (x, y) = center(restore);
        assert_eq!(hit(&note, x, y), None);
    }

    #[test]
    fn info_rows_and_footer_are_hit() {
        let content = Content::Info {
            site: "a.test".into(),
            secure: true,
            permissions: vec![
                (PermissionKind::Camera, PermissionState::Allow),
                (PermissionKind::Location, PermissionState::Block),
            ],
        };
        let (allow, block, forget) = row_controls(row_rect(1));
        assert!(allow.x > PADDING + 100.0, "room for the name");
        let (x, y) = center(allow);
        assert_eq!(
            hit(&content, x, y),
            Some(PopupHit::Set(
                PermissionKind::Location,
                PermissionState::Allow
            ))
        );
        let (x, y) = center(block);
        assert_eq!(
            hit(&content, x, y),
            Some(PopupHit::Set(
                PermissionKind::Location,
                PermissionState::Block
            ))
        );
        let (x, y) = center(forget);
        assert_eq!(
            hit(&content, x, y),
            Some(PopupHit::Forget(PermissionKind::Location))
        );
        let (reset, settings) = footer_links(2);
        assert!(settings.bottom() <= height(&content));
        let (x, y) = center(reset);
        assert_eq!(hit(&content, x, y), Some(PopupHit::ResetAll));
        let (x, y) = center(settings);
        assert_eq!(hit(&content, x, y), Some(PopupHit::Settings));
        // Without permissions there is nothing to reset.
        let empty = Content::Info {
            site: "a.test".into(),
            secure: false,
            permissions: Vec::new(),
        };
        let (reset, _) = footer_links(0);
        let (x, y) = center(reset);
        assert_eq!(hit(&empty, x, y), None);
    }
}
