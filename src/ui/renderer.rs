//! Paints the chrome — title bar, tab strip, toolbar, address pill, progress bar and the frame of
//! the page card — with Direct2D. Repaints happen only on change; the loading spinner and the
//! progress bar are the only animations.

use std::{collections::HashMap, rc::Rc};

use windows::{Win32::Foundation::HWND, core::Result};

use super::{
    bookmark_bar::{BarLayout, BarSlot, ITEM_HEIGHT},
    chrome::{ChromeHit, ChromeLayout},
    icons::{self, Icon},
    tab_strip::TabSlot,
    theme::{self, Palette, font, radius, size},
    url_display::{self, Security},
};
use crate::{
    browser::downloads::Summary,
    models::{Color, RectF, TabId, url_host},
    platform::{
        canvas::{Align, Canvas, Frame, Image, PathOp, TextFormat, Weight},
        window::CaptionButton,
    },
    services::bookmarks::Bookmark,
};

/// Stand-in favicon until favicons arrive (Segoe Fluent Icons / MDL2 Assets).
const GLOBE_GLYPH: &str = "\u{E774}";
const ADDRESS_PLACEHOLDER: &str = "Search or enter address";
const CHIP_HEIGHT: f32 = 26.0;
const CHIP_ICON: f32 = 13.0;
const EMPTY_BAR_HINT: &str = "Click the star in the address bar to add pages here";

/// What the title bar shows for one tab.
pub struct TabView<'a> {
    pub id: TabId,
    pub title: &'a str,
    pub loading: bool,
    /// Sleeping or discarded: dimmed, with a moon badge.
    pub resting: bool,
    pub audible: bool,
    pub muted: bool,
    pub favicon: Option<Rc<[u8]>>,
}

/// The active tab's toolbar state.
pub struct ToolbarState<'a> {
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
    /// The native field is showing; the pill draws only its frame and icon.
    pub editing: bool,
    /// URL to show in the pill; empty shows the placeholder.
    pub url: &'a str,
    /// The star: filled when bookmarked; `None` hides it (the page can't be bookmarked).
    pub bookmarked: Option<bool>,
    /// The page zoom when it isn't 100 % (the zoom chip).
    pub zoom: Option<u16>,
    /// The downloads button's state, while it is shown.
    pub downloads: Option<Summary>,
}

/// The loading bar on the page card's top edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// A sweep while the page loads; `phase` runs 0 → 1 per sweep.
    Sweep { phase: f32 },
    /// Full bar fading out after the load finished.
    Done { opacity: f32 },
}

pub struct ChromeState<'a> {
    pub tabs: &'a [TabView<'a>],
    pub active: Option<TabId>,
    pub hover: Option<ChromeHit>,
    pub pressed: Option<ChromeHit>,
    /// Toolbar control with keyboard focus; drawn with a focus ring.
    pub key_focus: Option<ChromeHit>,
    pub window_active: bool,
    pub maximized: bool,
    pub dark: bool,
    pub mica: bool,
    /// Rotation of the loading spinner, in degrees.
    pub spinner_deg: f32,
    pub toolbar: ToolbarState<'a>,
    pub progress: Option<Progress>,
    /// Sleeping or discarded tabs, for the memory pill.
    pub resting: usize,
    /// What the bookmarks bar shows, when the layout has one.
    pub bar: Option<BarView<'a>>,
}

/// The bookmarks bar's folders (the snapshot from the service worker).
#[derive(Clone, Copy)]
pub struct BarView<'a> {
    pub bar: &'a Bookmark,
    pub other: &'a Bookmark,
}

struct Fonts {
    tab: TextFormat,
    tab_active: TextFormat,
    favicon: TextFormat,
    chip: TextFormat,
    address: TextFormat,
    zoom: TextFormat,
    /// The "InPrivate" label: semibold, centered.
    label: TextFormat,
}

pub struct ChromeRenderer {
    canvas: Canvas,
    fonts: Fonts,
    /// Decoded favicons by tab, with the bytes they came from (`None`: undecodable).
    favicons: HashMap<TabId, (Rc<[u8]>, Option<Image>)>,
    /// Icons of the sites on the bookmarks bar, by host.
    bar_icons: HashMap<String, Image>,
}

impl ChromeRenderer {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let canvas = Canvas::new(hwnd)?;
        let text = |size, weight| canvas.text_format(font::TEXT, size, weight, Align::Leading);
        let fonts = Fonts {
            tab: text(font::TAB, Weight::Regular)?,
            tab_active: text(font::TAB, Weight::Semibold)?,
            favicon: canvas.text_format(font::ICONS, 14.0, Weight::Regular, Align::Center)?,
            chip: text(font::CHIP, Weight::Semibold)?,
            address: text(font::ADDRESS, Weight::Regular)?,
            zoom: canvas.text_format(font::TEXT, font::TAB, Weight::Regular, Align::Center)?,
            label: canvas.text_format(font::TEXT, font::TAB, Weight::Semibold, Align::Center)?,
        };
        Ok(Self {
            canvas,
            fonts,
            favicons: HashMap::new(),
            bar_icons: HashMap::new(),
        })
    }

    /// Width of a bookmark title on the bar, in DIPs.
    pub fn measure_bar_title(&self, title: &str) -> f32 {
        self.canvas.measure(title, &self.fonts.tab)
    }

    /// Decodes the bar's site icons (sent with each bookmarks snapshot).
    pub fn set_bar_icons(&mut self, icons: &[(String, Vec<u8>)]) {
        self.bar_icons = icons
            .iter()
            .filter_map(|(host, png)| Some((host.clone(), self.canvas.decode_image(png)?)))
            .collect();
    }

    pub fn resize(&mut self) {
        self.canvas.resize();
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.canvas.set_dpi(dpi);
    }

    /// Decodes new favicons and forgets those of closed tabs.
    fn update_favicons(&mut self, tabs: &[TabView]) {
        self.favicons.retain(|id, (bytes, _)| {
            tabs.iter()
                .any(|t| t.id == *id && t.favicon.as_ref().is_some_and(|f| Rc::ptr_eq(f, bytes)))
        });
        for tab in tabs {
            if let Some(bytes) = &tab.favicon
                && !self.favicons.contains_key(&tab.id)
            {
                let image = self.canvas.decode_image(bytes);
                self.favicons.insert(tab.id, (bytes.clone(), image));
            }
        }
    }

    pub fn paint(&mut self, layout: &ChromeLayout, state: &ChromeState) -> Result<()> {
        self.update_favicons(state.tabs);
        let (fonts, favicons, bar_icons) = (&self.fonts, &self.favicons, &self.bar_icons);
        self.canvas.draw(|f| {
            let p = theme::palette(state.dark);
            if layout.fullscreen {
                f.clear(p.page);
                return;
            }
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
            let ctx = Ctx {
                f,
                fonts,
                favicons,
                p,
                state,
                dim,
            };
            ctx.page_card(layout.page);
            ctx.title_bar(layout);
            ctx.toolbar(layout);
            if let (Some(bar), Some(view)) = (&layout.bar, state.bar) {
                ctx.bookmarks_bar(bar, view, bar_icons);
            }
            if let Some(pill) = layout.toolbar.memory_pill {
                ctx.memory_pill(pill, state.resting);
            }
            if let Some(progress) = state.progress {
                ctx.progress(layout.page, progress);
            }
        })
    }
}

/// Everything one paint needs.
struct Ctx<'a> {
    f: &'a Frame<'a>,
    fonts: &'a Fonts,
    favicons: &'a HashMap<TabId, (Rc<[u8]>, Option<Image>)>,
    p: &'a Palette,
    state: &'a ChromeState<'a>,
    dim: f32,
}

impl Ctx<'_> {
    fn icon_color(&self) -> Color {
        self.p.icon.faded(self.dim)
    }

    /// Hover/pressed background for a button.
    fn button_bg(&self, r: RectF, target: ChromeHit, radius: f32) {
        if self.state.pressed == Some(target) {
            self.f.fill_rounded(r, radius, self.p.pressed);
        } else if self.state.hover == Some(target) {
            self.f.fill_rounded(r, radius, self.p.hover);
        }
    }

    /// Ring and soft shadow around the floating page card; the web view fills the inside.
    fn page_card(&self, page: RectF) {
        let p = self.p;
        for i in 1..=4 {
            let d = i as f32 * 1.5;
            let shadow = RectF::new(
                page.x - d,
                page.y - d + 2.0,
                page.width + 2.0 * d,
                page.height + 2.0 * d,
            );
            self.f
                .stroke_rounded(shadow, radius::PAGE + d, 1.5, p.page_shadow.faded(0.5));
        }
        self.f.fill_rounded(page, radius::PAGE, p.page);
        self.f
            .stroke_rounded(page.inset(-0.5), radius::PAGE + 0.5, 1.0, p.page_ring);
    }

    fn title_bar(&self, layout: &ChromeLayout) {
        let strip = &layout.strip;
        draw_logo(self.f, strip.logo, self.p);
        if let Some(label) = strip.label {
            self.in_private_label(label);
        }
        for slot in &strip.tabs {
            if let Some(tab) = self.state.tabs.iter().find(|t| t.id == slot.id) {
                self.tab(slot, tab);
            }
        }
        self.button_bg(strip.new_tab, ChromeHit::NewTab, radius::BUTTON);
        icons::draw(
            self.f,
            Icon::Plus,
            strip.new_tab.centered_square(14.0),
            self.icon_color(),
        );
        for (button, rect) in strip.captions {
            self.caption_button(button, rect);
        }
    }

    fn tab(&self, slot: &TabSlot, tab: &TabView) {
        let (f, p, state, dim) = (self.f, self.p, self.state, self.dim);
        let active = state.active == Some(tab.id);
        let hovered = matches!(
            state.hover,
            Some(ChromeHit::Tab(id) | ChromeHit::TabClose(id)) if id == tab.id
        );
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
            // Sleeping tabs show their favicon at 45 % (tokens.md §7).
            let rest = if tab.resting {
                theme::INACTIVE_OPACITY
            } else {
                1.0
            };
            match self
                .favicons
                .get(&tab.id)
                .and_then(|(_, image)| image.as_ref())
            {
                Some(image) => f.image(image, slot.icon, dim * rest),
                None => f.text(
                    GLOBE_GLYPH,
                    &self.fonts.favicon,
                    slot.icon,
                    color.faded(dim * rest),
                ),
            }
        }

        if slot.pinned {
            return;
        }

        let (format, color) = if active {
            (&self.fonts.tab_active, p.text_primary)
        } else if hovered && !tab.resting {
            (&self.fonts.tab, p.text_primary)
        } else {
            (&self.fonts.tab, p.text_secondary)
        };
        let show_close = active || hovered;
        // A badge (moon, speaker) takes the close button's place, or sits just left of it.
        let badge = if tab.audible || tab.muted {
            Some(if tab.muted {
                (Icon::SpeakerMuted, p.icon)
            } else {
                (Icon::Speaker, p.icon)
            })
        } else if tab.resting {
            Some((Icon::Moon, p.sleeping))
        } else {
            None
        };
        let badge_rect = if show_close {
            RectF {
                x: slot.close.x - slot.close.width,
                ..slot.close
            }
        } else {
            slot.close
        };
        let title_area = match (show_close, badge.is_some()) {
            (false, false) => slot.title_wide,
            (true, true) => RectF {
                width: (badge_rect.x - 2.0 - slot.title.x).max(0.0),
                ..slot.title
            },
            _ => slot.title,
        };
        f.text(tab.title, format, title_area, color.faded(dim));
        if let Some((icon, color)) = badge {
            icons::draw(f, icon, badge_rect.centered_square(12.0), color.faded(dim));
        }

        if show_close {
            let close = slot.close.centered_square(18.0);
            self.button_bg(close, ChromeHit::TabClose(tab.id), 6.0);
            icons::draw(
                f,
                Icon::Close,
                close.centered_square(10.0),
                self.icon_color(),
            );
        }
    }

    fn caption_button(&self, button: CaptionButton, rect: RectF) {
        let (f, p, state) = (self.f, self.p, self.state);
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
        let icon = match button {
            CaptionButton::Minimize => Icon::Minimize,
            CaptionButton::Maximize if state.maximized => Icon::Restore,
            CaptionButton::Maximize => Icon::Maximize,
            CaptionButton::Close => Icon::CaptionClose,
        };
        let color = if is_close && background.is_some() {
            Color::rgb(0xFFFFFF)
        } else {
            self.icon_color()
        };
        icons::draw(f, icon, rect.centered_square(10.0), color);
    }

    fn toolbar(&self, layout: &ChromeLayout) {
        let (t, s) = (&layout.toolbar, &self.state.toolbar);
        let reload_icon = if s.loading { Icon::Stop } else { Icon::Reload };
        for (rect, target, icon, enabled) in [
            (t.back, ChromeHit::Back, Icon::Back, s.can_go_back),
            (
                t.forward,
                ChromeHit::Forward,
                Icon::Forward,
                s.can_go_forward,
            ),
            (t.reload, ChromeHit::Reload, reload_icon, true),
            (t.menu, ChromeHit::Menu, Icon::Menu, true),
        ] {
            let color = if enabled {
                self.button_bg(rect, target, radius::BUTTON);
                self.icon_color()
            } else {
                self.p.text_disabled.faded(self.dim)
            };
            icons::draw(self.f, icon, rect.centered_square(size::GLYPH), color);
            if self.state.key_focus == Some(target) {
                // Keyboard focus ring: 2 dip accent, just outside the button.
                self.f
                    .stroke_rounded(rect.inset(-1.0), radius::BUTTON + 1.0, 2.0, self.p.accent);
            }
        }
        if let (Some(rect), Some(summary)) = (t.downloads, s.downloads) {
            self.downloads_button(rect, summary);
        }
        self.address_pill(layout);
    }

    /// The download glyph; a ring around it shows the progress of running downloads (a quarter
    /// arc when their size isn't known), and a dot that one finished since the flyout was opened.
    fn downloads_button(&self, rect: RectF, summary: Summary) {
        let (f, p) = (self.f, self.p);
        self.button_bg(rect, ChromeHit::Downloads, radius::BUTTON);
        let color = if summary.active > 0 {
            p.accent.faded(self.dim)
        } else {
            self.icon_color()
        };
        icons::draw(f, Icon::Download, rect.centered_square(size::GLYPH), color);
        let center = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        let radius = rect.width / 2.0 - 4.0;
        if summary.active > 0 {
            f.arc(center, radius, 0.0, 359.9, 2.0, p.chip);
            let sweep = summary
                .fraction
                .map_or(90.0, |x| (x * 360.0).clamp(4.0, 359.9));
            f.arc(center, radius, 0.0, sweep, 2.0, p.accent.faded(self.dim));
        }
        if summary.unseen {
            f.fill_circle((rect.right() - 9.0, rect.y + 9.0), 3.5, p.accent);
        }
        if self.state.key_focus == Some(ChromeHit::Downloads) {
            f.stroke_rounded(rect.inset(-1.0), radius::BUTTON + 1.0, 2.0, p.accent);
        }
    }

    fn bookmarks_bar(&self, bar: &BarLayout, view: BarView, icons: &HashMap<String, Image>) {
        let (f, p) = (self.f, self.p);
        if view.bar.children.is_empty() {
            let hint = RectF {
                x: bar.row.x + 16.0,
                width: (bar.row.width - 32.0).max(0.0),
                ..bar.row
            };
            f.text(
                EMPTY_BAR_HINT,
                &self.fonts.tab,
                hint,
                p.text_secondary.faded(self.dim),
            );
        }
        for slot in &bar.items {
            if let Some(bookmark) = view.bar.children.get(slot.index) {
                self.bar_chip(slot, ChromeHit::BarItem(slot.index), bookmark, icons);
            }
        }
        if let Some(rect) = bar.overflow {
            self.button_bg(rect, ChromeHit::BarOverflow, radius::BUTTON);
            icons::draw(
                f,
                Icon::Overflow,
                rect.centered_square(size::GLYPH),
                self.icon_color(),
            );
        }
        if let Some(slot) = &bar.other {
            self.bar_chip(slot, ChromeHit::BarOther, view.other, icons);
        }
    }

    fn bar_chip(
        &self,
        slot: &BarSlot,
        hit: ChromeHit,
        bookmark: &Bookmark,
        icons: &HashMap<String, Image>,
    ) {
        let (f, p) = (self.f, self.p);
        self.button_bg(slot.rect, hit, radius::BUTTON);
        match &bookmark.url {
            None => icons::draw(f, Icon::Folder, slot.icon, self.icon_color()),
            Some(url) => match icons.get(&url_host(url)) {
                Some(image) => f.image(image, slot.icon, self.dim),
                None => f.text(
                    GLOBE_GLYPH,
                    &self.fonts.favicon,
                    slot.icon,
                    p.text_secondary.faded(self.dim),
                ),
            },
        }
        if slot.title.width > 0.0 {
            f.text(
                &bookmark.title,
                &self.fonts.tab,
                RectF {
                    height: ITEM_HEIGHT,
                    ..slot.title
                },
                p.text_primary.faded(self.dim),
            );
        }
    }

    /// The star button inside the address pill: outline, or filled in the accent when bookmarked.
    fn star(&self, rect: RectF, bookmarked: bool) {
        self.button_bg(rect, ChromeHit::Star, rect.height / 2.0);
        let (icon, color) = if bookmarked {
            (Icon::StarFilled, self.p.accent.faded(self.dim))
        } else {
            (Icon::Star, self.icon_color())
        };
        icons::draw(self.f, icon, rect.centered_square(size::GLYPH), color);
        if self.state.key_focus == Some(ChromeHit::Star) {
            self.f.stroke_rounded(
                rect.inset(-1.0),
                rect.height / 2.0 + 1.0,
                2.0,
                self.p.accent,
            );
        }
    }

    /// "125%" in the address pill; a button that resets the zoom.
    fn zoom_chip(&self, rect: RectF, percent: u16) {
        self.button_bg(rect, ChromeHit::Zoom, rect.height / 2.0);
        let color = self.p.text_secondary.faded(self.dim);
        self.f
            .text(&format!("{percent}%"), &self.fonts.zoom, rect, color);
        if self.state.key_focus == Some(ChromeHit::Zoom) {
            self.f.stroke_rounded(
                rect.inset(-1.0),
                rect.height / 2.0 + 1.0,
                2.0,
                self.p.accent,
            );
        }
    }

    fn address_pill(&self, layout: &ChromeLayout) {
        let (f, p, s) = (self.f, self.p, &self.state.toolbar);
        let t = &layout.toolbar;
        let pill = t.address;
        f.fill_rounded(pill, radius::ADDRESS, p.input);
        if s.editing {
            f.stroke_rounded(pill.inset(1.0), radius::ADDRESS - 1.0, 2.0, p.accent);
        } else {
            f.stroke_rounded(pill.inset(0.5), radius::ADDRESS - 0.5, 1.0, p.input_ring);
        }
        if let Some(bookmarked) = s.bookmarked {
            self.star(t.star, bookmarked);
        }
        if let (Some(rect), Some(percent)) = (t.zoom, s.zoom) {
            self.zoom_chip(rect, percent);
        }
        let secondary = p.text_secondary.faded(self.dim);
        if s.url.is_empty() {
            icons::draw(f, Icon::Search, t.address_icon, secondary);
            if !s.editing {
                f.text(ADDRESS_PLACEHOLDER, &self.fonts.address, t.edit, secondary);
            }
            return;
        }
        let shown = url_display::describe(s.url);
        let security_icon = match shown.security {
            Security::Secure => Some((Icon::Lock, self.icon_color())),
            Security::NotSecure => Some((Icon::Warning, p.danger_glyph.faded(self.dim))),
            Security::Plain => None,
        };
        if s.editing {
            let (icon, color) = security_icon.unwrap_or((Icon::Search, secondary));
            icons::draw(f, icon, t.address_icon, color);
            return;
        }
        if shown.host.is_empty() {
            let area = RectF {
                x: t.address_icon.x,
                width: t.edit.right() - t.address_icon.x,
                ..t.edit
            };
            f.text(
                shown.rest,
                &self.fonts.address,
                area,
                p.text_primary.faded(self.dim),
            );
            return;
        }
        // Site chip: [icon host], then the rest of the address in secondary text.
        let mid = pill.y + pill.height / 2.0;
        let text_w = f.measure(shown.host, &self.fonts.chip);
        let chip_w = (8.0 + CHIP_ICON + 6.0 + text_w + 10.0).min(pill.width * 0.6);
        let chip = RectF::new(pill.x + 6.0, mid - CHIP_HEIGHT / 2.0, chip_w, CHIP_HEIGHT);
        f.fill_rounded(chip, CHIP_HEIGHT / 2.0, p.chip);
        let icon_rect = RectF::new(chip.x + 8.0, mid - CHIP_ICON / 2.0, CHIP_ICON, CHIP_ICON);
        if layout.site {
            self.button_bg(t.site, ChromeHit::Site, t.site.height / 2.0);
            if self.state.key_focus == Some(ChromeHit::Site) {
                f.stroke_rounded(t.site.inset(-1.0), t.site.height / 2.0 + 1.0, 2.0, p.accent);
            }
        }
        if let Some((icon, color)) = security_icon {
            icons::draw(f, icon, icon_rect, color);
        }
        let host_x = icon_rect.right() + 6.0;
        let host = RectF::new(
            host_x,
            chip.y,
            (chip.right() - 10.0 - host_x).max(0.0),
            chip.height,
        );
        f.text(
            shown.host,
            &self.fonts.chip,
            host,
            p.text_primary.faded(self.dim),
        );
        let rest_x = chip.right() + 8.0;
        let rest = RectF::new(
            rest_x,
            t.edit.y,
            (t.edit.right() - rest_x).max(0.0),
            t.edit.height,
        );
        f.text(shown.rest, &self.fonts.address, rest, secondary);
    }

    /// "InPrivate" before the tabs of an InPrivate window, in `accent.soft` like the memory pill.
    fn in_private_label(&self, r: RectF) {
        let (f, p) = (self.f, self.p);
        f.fill_rounded(r, r.height / 2.0, p.accent_soft);
        let ink = p.accent_on_soft.faded(self.dim);
        f.text("InPrivate", &self.fonts.label, r, ink);
    }

    /// "N sleeping" in `accent.soft` (tokens.md §8).
    fn memory_pill(&self, pill: RectF, resting: usize) {
        let (f, p) = (self.f, self.p);
        f.fill_rounded(pill, pill.height / 2.0, p.accent_soft);
        let ink = p.accent_on_soft.faded(self.dim);
        let mid = pill.y + pill.height / 2.0;
        let moon = RectF::new(pill.x + 10.0, mid - 6.5, 13.0, 13.0);
        icons::draw(f, Icon::Moon, moon, ink);
        let text = format!("{resting} sleeping");
        let label = RectF::new(
            moon.right() + 6.0,
            pill.y,
            pill.right() - 10.0 - moon.right() - 6.0,
            pill.height,
        );
        f.text(&text, &self.fonts.tab_active, label, ink);
    }

    /// The 2 dip loading bar along the page card's top edge.
    fn progress(&self, page: RectF, progress: Progress) {
        let y = page.y - size::PROGRESS;
        let (left, right) = (
            page.x + radius::PAGE / 2.0,
            page.right() - radius::PAGE / 2.0,
        );
        let width = (right - left).max(0.0);
        let (x0, x1, opacity) = match progress {
            Progress::Sweep { phase } => {
                // A segment 30 % wide sweeps in from the left and out at the right.
                let segment = width * 0.3;
                let start = left - segment + phase * (width + segment);
                (start.max(left), (start + segment).min(right), 1.0)
            }
            Progress::Done { opacity } => (left, right, opacity),
        };
        if x1 > x0 {
            let bar = RectF::new(x0, y, x1 - x0, size::PROGRESS);
            self.f
                .fill_rounded(bar, size::PROGRESS / 2.0, self.p.accent.faded(opacity));
        }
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
