//! The downloads flyout (ADR 0014): a popup under the toolbar's downloads button with this run's
//! newest downloads and their controls, drawn with Direct2D like the address bar dropdown. It
//! never takes the keyboard; the app decides what a click does. Layout and text are pure.

use windows::{Win32::Foundation::HWND, core::Result};

use super::{
    icons::{self, Icon},
    theme::{self, font},
};
use crate::{
    browser::downloads::Download,
    models::{DownloadError, DownloadId, DownloadState, Rect, RectF},
    platform::{
        canvas::{Align, Canvas, TextFormat, Weight},
        window,
    },
};

pub const WIDTH: f32 = 360.0;
/// Rows shown; older downloads are on `drift://downloads`.
pub const MAX_ROWS: usize = 6;
const PADDING: f32 = 6.0;
const HEADER: f32 = 40.0;
const ROW: f32 = 56.0;
const FOOTER: f32 = 40.0;
const ICON: f32 = 20.0;
const BUTTON: f32 = 28.0;
const BUTTON_GAP: f32 = 2.0;
/// Keep and Discard are words, not icons: the choice matters.
const TEXT_BUTTON: f32 = 64.0;
/// Gap between the button and the flyout.
const GAP: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pause,
    Resume,
    Cancel,
    Show,
    /// A finished dangerous download (ADR 0016).
    Keep,
    Discard,
}

impl Action {
    fn width(self) -> f32 {
        match self {
            Self::Keep | Self::Discard => TEXT_BUTTON,
            _ => BUTTON,
        }
    }

    fn label(self) -> Option<&'static str> {
        match self {
            Self::Keep => Some("Keep"),
            Self::Discard => Some("Discard"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyoutHit {
    /// The row itself: opens the file once it is complete.
    Row(DownloadId),
    Button(DownloadId, Action),
    /// "See all downloads".
    SeeAll,
}

/// The buttons a download in this state has, left to right.
pub fn actions(d: &Download) -> &'static [Action] {
    if d.needs_decision() {
        return &[Action::Keep, Action::Discard];
    }
    match d.state {
        DownloadState::InProgress => &[Action::Pause, Action::Cancel],
        DownloadState::Paused => &[Action::Resume, Action::Cancel],
        DownloadState::Failed if d.can_resume => &[Action::Resume, Action::Cancel],
        DownloadState::Completed => &[Action::Show],
        DownloadState::Failed | DownloadState::Cancelled => &[],
    }
}

pub fn height(rows: usize) -> f32 {
    HEADER + rows.max(1) as f32 * ROW + FOOTER + 2.0 * PADDING
}

fn row_rect(i: usize) -> RectF {
    RectF::new(
        PADDING,
        PADDING + HEADER + i as f32 * ROW,
        WIDTH - 2.0 * PADDING,
        ROW,
    )
}

fn button_rects(row: RectF, acts: &[Action]) -> impl Iterator<Item = RectF> + '_ {
    let right = row.x + row.width - 10.0;
    (0..acts.len()).map(move |i| {
        let after: f32 = acts[i..].iter().map(|a| a.width() + BUTTON_GAP).sum();
        RectF::new(
            right - after + BUTTON_GAP,
            row.y + (ROW - BUTTON) / 2.0,
            acts[i].width(),
            BUTTON,
        )
    })
}

fn footer_rect(rows: usize) -> RectF {
    RectF::new(
        PADDING,
        PADDING + HEADER + rows.max(1) as f32 * ROW,
        WIDTH - 2.0 * PADDING,
        FOOTER,
    )
}

/// What is under (x, y), in DIPs from the flyout's top left.
pub fn hit(rows: &[Download], x: f32, y: f32) -> Option<FlyoutHit> {
    if footer_rect(rows.len()).contains(x, y) {
        return Some(FlyoutHit::SeeAll);
    }
    rows.iter().enumerate().find_map(|(i, d)| {
        let r = row_rect(i);
        if !r.contains(x, y) {
            return None;
        }
        let acts = actions(d);
        button_rects(r, acts)
            .zip(acts)
            .find(|(b, _)| b.contains(x, y))
            .map(|(_, &a)| FlyoutHit::Button(d.id, a))
            .or(Some(FlyoutHit::Row(d.id)))
    })
}

/// "1.4 MB", "980 KB", "512 B".
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    value /= 1000.0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// The line under the file name.
pub fn status(d: &Download) -> String {
    if d.needs_decision() {
        return "Can harm your computer".into();
    }
    let amount = match d.total {
        Some(total) => format!("{} of {}", format_bytes(d.received), format_bytes(total)),
        None => format_bytes(d.received),
    };
    match d.state {
        DownloadState::InProgress => amount,
        DownloadState::Paused => format!("Paused · {amount}"),
        DownloadState::Completed => format!("Done · {}", format_bytes(d.received)),
        DownloadState::Cancelled => "Cancelled".into(),
        DownloadState::Failed => format!(
            "Failed · {}",
            match d.error {
                Some(DownloadError::Network) => "network error",
                Some(DownloadError::Server) => "the site's server refused it",
                Some(DownloadError::NoSpace) => "the disk is full",
                Some(DownloadError::File) => "couldn't save the file",
                Some(DownloadError::Blocked) => "blocked",
                Some(DownloadError::Shutdown) => "Drift closed",
                Some(DownloadError::Other) | None => "unknown error",
            }
        ),
    }
}

fn tooltip_icon(action: Action) -> Icon {
    match action {
        Action::Pause => Icon::Pause,
        Action::Resume => Icon::Play,
        Action::Cancel => Icon::Close,
        Action::Show => Icon::Folder,
        Action::Keep | Action::Discard => Icon::Close,
    }
}

struct Fonts {
    title: TextFormat,
    name: TextFormat,
    status: TextFormat,
    link: TextFormat,
    button: TextFormat,
}

pub struct DownloadsFlyout {
    hwnd: HWND,
    canvas: Canvas,
    fonts: Fonts,
    rows: Vec<Download>,
    hover: Option<FlyoutHit>,
    visible: bool,
    /// Where it was last shown (screen pixels) and at which DPI.
    placed: Rect,
    dpi: u32,
}

impl DownloadsFlyout {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let canvas = Canvas::new(hwnd)?;
        let fonts = Fonts {
            title: canvas.text_format(font::TEXT, 14.0, Weight::Semibold, Align::Leading)?,
            name: canvas.text_format(font::TEXT, font::TAB, Weight::Semibold, Align::Leading)?,
            status: canvas.text_format(font::TEXT, 12.0, Weight::Regular, Align::Leading)?,
            link: canvas.text_format(font::TEXT, font::TAB, Weight::Semibold, Align::Center)?,
            button: canvas.text_format(font::TEXT, font::TAB, Weight::Semibold, Align::Center)?,
        };
        Ok(Self {
            hwnd,
            canvas,
            fonts,
            rows: Vec::new(),
            hover: None,
            visible: false,
            placed: Rect::default(),
            dpi: 96,
        })
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn rows(&self) -> &[Download] {
        &self.rows
    }

    /// The newest downloads; resizes the flyout if their number changed.
    pub fn set_rows<'a>(&mut self, rows: impl Iterator<Item = &'a Download>) {
        let rows: Vec<Download> = rows.take(MAX_ROWS).cloned().collect();
        if rows == self.rows {
            return;
        }
        let resize = rows.len() != self.rows.len();
        self.rows = rows;
        if self.visible && resize {
            let s = self.dpi as f32 / 96.0;
            self.placed.height = (height(self.rows.len()) * s).round() as i32;
            window::show_popup(self.hwnd, self.placed);
            self.canvas.resize();
        }
        window::invalidate(self.hwnd, None);
    }

    pub fn set_hover(&mut self, hover: Option<FlyoutHit>) {
        if hover != self.hover {
            self.hover = hover;
            window::invalidate(self.hwnd, None);
        }
    }

    /// Shows the flyout under `button` (client DIPs of `owner`), its right edge on the button's.
    pub fn show(&mut self, owner: HWND, button: RectF, dpi: u32) {
        let s = dpi as f32 / 96.0;
        let (x, y) = window::client_to_screen(
            owner,
            (
                ((button.right() - WIDTH).max(0.0) * s).round() as i32,
                ((button.bottom() + GAP) * s).round() as i32,
            ),
        );
        let r = Rect {
            x,
            y,
            width: (WIDTH * s).round() as i32,
            height: (height(self.rows.len()) * s).round() as i32,
        };
        window::show_popup(self.hwnd, r);
        (self.placed, self.dpi) = (r, dpi);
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
    }

    pub fn paint(&mut self, dark: bool) -> Result<()> {
        let (rows, fonts, hover) = (&self.rows, &self.fonts, self.hover);
        self.canvas.draw(|f| {
            let p = theme::palette(dark);
            f.clear(p.input);
            f.text(
                "Downloads",
                &fonts.title,
                RectF::new(PADDING + 12.0, PADDING, WIDTH - 40.0, HEADER),
                p.text_primary,
            );
            if rows.is_empty() {
                f.text(
                    "Nothing downloaded yet",
                    &fonts.status,
                    RectF::new(PADDING + 12.0, row_rect(0).y, WIDTH - 40.0, ROW),
                    p.text_secondary,
                );
            }
            for (i, d) in rows.iter().enumerate() {
                let r = row_rect(i);
                let warn = d.needs_decision();
                if hover == Some(FlyoutHit::Row(d.id))
                    && d.state == DownloadState::Completed
                    && !warn
                {
                    f.fill_rounded(r, 8.0, p.hover);
                }
                let icon = RectF::new(r.x + 12.0, r.y + (ROW - ICON) / 2.0, ICON, ICON);
                let dim = matches!(d.state, DownloadState::Cancelled | DownloadState::Failed);
                let (glyph, color) = if warn {
                    (Icon::Warning, p.danger_glyph)
                } else if dim {
                    (Icon::File, p.text_disabled)
                } else {
                    (Icon::File, p.icon)
                };
                icons::draw(f, glyph, icon, color);
                let acts = actions(d);
                let buttons: Vec<RectF> = button_rects(r, acts).collect();
                let x = icon.right() + 12.0;
                let right = buttons.first().map_or(r.right() - 12.0, |b| b.x - 8.0);
                let w = (right - x).max(0.0);
                let name_color = if dim {
                    p.text_secondary
                } else {
                    p.text_primary
                };
                f.text(
                    d.file_name(),
                    &fonts.name,
                    RectF::new(x, r.y + 9.0, w, 20.0),
                    name_color,
                );
                let status_color = if d.state == DownloadState::Failed || warn {
                    p.danger_glyph
                } else {
                    p.text_secondary
                };
                f.text(
                    &status(d),
                    &fonts.status,
                    RectF::new(x, r.y + 29.0, w, 18.0),
                    status_color,
                );
                if d.state.is_active() {
                    let bar = RectF::new(x, r.y + ROW - 7.0, w, 3.0);
                    f.fill_rounded(bar, 1.5, p.chip);
                    if let Some(fraction) = d.fraction() {
                        let done = RectF::new(bar.x, bar.y, bar.width * fraction, bar.height);
                        let color = if d.state == DownloadState::Paused {
                            p.text_disabled
                        } else {
                            p.accent
                        };
                        f.fill_rounded(done, 1.5, color);
                    }
                }
                for (b, &a) in buttons.iter().zip(acts) {
                    let hovered = hover == Some(FlyoutHit::Button(d.id, a));
                    if let Some(label) = a.label() {
                        let bg = if hovered { p.hover } else { p.chip };
                        f.fill_rounded(*b, BUTTON / 2.0, bg);
                        let color = if a == Action::Discard {
                            p.accent
                        } else {
                            p.text_primary
                        };
                        f.text(label, &fonts.button, *b, color);
                        continue;
                    }
                    if hovered {
                        f.fill_rounded(*b, BUTTON / 2.0, p.hover);
                    }
                    let g = RectF::new(b.x + 7.0, b.y + 7.0, 14.0, 14.0);
                    icons::draw(f, tooltip_icon(a), g, p.icon);
                }
            }
            let footer = footer_rect(rows.len());
            f.line(
                (footer.x, footer.y),
                (footer.right(), footer.y),
                1.0,
                p.input_ring,
            );
            if hover == Some(FlyoutHit::SeeAll) {
                f.fill_rounded(footer, 8.0, p.hover);
            }
            f.text("See all downloads", &fonts.link, footer, p.accent);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TabId;

    fn download(id: u64, state: DownloadState) -> Download {
        Download {
            id: DownloadId(id),
            tab: TabId(1),
            url: "https://a.test/f.zip".into(),
            path: r"C:\Downloads\f.zip".into(),
            total: Some(4_000_000),
            received: 1_500_000,
            state,
            error: None,
            can_resume: false,
            keep_as: None,
        }
    }

    #[test]
    fn rows_buttons_and_footer_are_hit() {
        let rows = [
            download(1, DownloadState::InProgress),
            download(2, DownloadState::Completed),
        ];
        let r0 = row_rect(0);
        let mid = r0.y + ROW / 2.0;
        assert_eq!(
            hit(&rows, r0.x + 20.0, mid),
            Some(FlyoutHit::Row(DownloadId(1)))
        );
        let buttons: Vec<RectF> = button_rects(r0, &[Action::Pause, Action::Cancel]).collect();
        assert!(buttons[0].right() < buttons[1].x);
        assert!(buttons[1].right() <= r0.right());
        assert_eq!(
            hit(&rows, buttons[0].x + 4.0, mid),
            Some(FlyoutHit::Button(DownloadId(1), Action::Pause))
        );
        assert_eq!(
            hit(&rows, buttons[1].x + 4.0, mid),
            Some(FlyoutHit::Button(DownloadId(1), Action::Cancel))
        );
        let r1 = row_rect(1);
        let show = button_rects(r1, &[Action::Show]).next().unwrap();
        assert_eq!(
            hit(&rows, show.x + 4.0, r1.y + ROW / 2.0),
            Some(FlyoutHit::Button(DownloadId(2), Action::Show))
        );
        let footer = footer_rect(2);
        assert_eq!(hit(&rows, 100.0, footer.y + 10.0), Some(FlyoutHit::SeeAll));
        assert_eq!(hit(&rows, 100.0, 10.0), None, "header");
        assert_eq!(height(2), footer.bottom() + PADDING);
    }

    #[test]
    fn a_finished_dangerous_download_asks_keep_or_discard() {
        let mut d = download(1, DownloadState::InProgress);
        d.keep_as = Some(r"C:\Downloads\setup.exe".into());
        assert_eq!(
            actions(&d),
            &[Action::Pause, Action::Cancel],
            "not while running"
        );
        d.state = DownloadState::Completed;
        assert_eq!(actions(&d), &[Action::Keep, Action::Discard]);
        assert_eq!(d.file_name(), "setup.exe");
        assert_eq!(status(&d), "Can harm your computer");
        let r = row_rect(0);
        let [keep, discard]: [RectF; 2] = button_rects(r, actions(&d))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(keep.width, TEXT_BUTTON);
        assert!(keep.right() < discard.x && discard.right() <= r.right());
        let rows = [d];
        assert_eq!(
            hit(&rows, discard.x + 4.0, r.y + ROW / 2.0),
            Some(FlyoutHit::Button(DownloadId(1), Action::Discard))
        );
    }

    #[test]
    fn status_lines() {
        assert_eq!(
            status(&download(1, DownloadState::InProgress)),
            "1.5 MB of 4.0 MB"
        );
        assert_eq!(
            status(&download(1, DownloadState::Paused)),
            "Paused · 1.5 MB of 4.0 MB"
        );
        let mut failed = download(1, DownloadState::Failed);
        failed.error = Some(DownloadError::NoSpace);
        assert_eq!(status(&failed), "Failed · the disk is full");
        assert!(actions(&failed).is_empty());
        failed.can_resume = true;
        assert_eq!(actions(&failed), &[Action::Resume, Action::Cancel]);
        assert_eq!(format_bytes(999), "999 B");
        assert_eq!(format_bytes(1_000), "1.0 KB");
        assert_eq!(format_bytes(25_400_000), "25 MB");
        assert_eq!(format_bytes(1_073_741_824), "1.1 GB");
    }
}
