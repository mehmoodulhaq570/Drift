//! Address bar suggestions in the window (ADR 0010): what's typed goes to the service worker;
//! its answer becomes the dropdown and the inline completion; choosing a row acts on it.

use std::time::Instant;

use tracing::debug;

use super::App;
use crate::{
    browser::{
        commands::Command,
        suggest::{self, Kind, OpenTab, typed_form},
    },
    services::history::Candidate,
    ui::suggestion_popup,
};

#[derive(Debug, Default)]
pub(super) struct Omnibox {
    /// What the user typed, without any inline completion.
    typed: String,
    /// Text Drift itself put in the field; the change notification it causes isn't typing.
    shown: Option<String>,
    /// Numbers the requests; only the answer to the latest is used.
    generation: u64,
    sent: Option<Instant>,
    /// The last change added text at the end: completing it inline is welcome.
    may_complete: bool,
    /// Backspace or Delete is being handled: the change it makes must not complete again.
    deleting: bool,
}

impl App {
    /// The address field's text changed (posted after `EN_CHANGE`).
    pub fn on_address_edited(&mut self) {
        if !self.editing || !self.address_bar.has_focus() {
            return;
        }
        let text = self.address_bar.text();
        if self.omnibox.shown.as_deref() == Some(text.as_str()) {
            return;
        }
        self.omnibox.shown = None;
        let (start, end) = self.address_bar.selection();
        let at_end = start == end && end == text.encode_utf16().count();
        let grew = text.len() > self.omnibox.typed.len() && text.starts_with(&self.omnibox.typed);
        let deleting = std::mem::take(&mut self.omnibox.deleting);
        self.omnibox.may_complete = at_end && grew && !deleting;
        self.omnibox.typed.clone_from(&text);
        if text.trim().is_empty() {
            self.close_suggestions();
            return;
        }
        self.omnibox.generation += 1;
        self.omnibox.sent = Some(Instant::now());
        self.services.suggest(self.omnibox.generation, text);
    }

    /// The service worker's answer to a suggestion request.
    pub(super) fn on_suggestions(
        &mut self,
        generation: u64,
        text: &str,
        ranked: &[Candidate],
        icons: &[(String, Vec<u8>)],
    ) {
        if generation != self.omnibox.generation || !self.editing {
            return;
        }
        let active = self.browser.tabs().active_id();
        let tabs: Vec<OpenTab> = self
            .browser
            .tabs()
            .iter()
            .filter(|t| Some(t.id) != active && !t.is_new_tab_page())
            .map(|t| OpenTab {
                id: t.id,
                title: &t.title,
                url: &t.url,
            })
            .collect();
        let suggestions = suggest::build(text, ranked, &tabs, self.browser.search());
        if let Some(sent) = self.omnibox.sent.take() {
            debug!(
                ms = sent.elapsed().as_secs_f64() * 1000.0,
                rows = suggestions.rows.len(),
                "suggestions shown"
            );
        }
        if self.omnibox.may_complete
            && let Some(full) = &suggestions.inline
            && self.address_bar.text() == text
        {
            self.omnibox.shown = Some(full.clone());
            self.address_bar
                .set_text_selecting_from(full, text.encode_utf16().count());
        }
        self.popup.set_rows(suggestions.rows, icons);
        self.show_suggestions();
    }

    fn show_suggestions(&mut self) {
        let pill = self.chrome_layout().toolbar.address;
        let dpi = self.dpi();
        self.popup.show(self.hwnd, pill, dpi);
    }

    /// Closes the dropdown and drops answers still on their way.
    pub(super) fn close_suggestions(&mut self) {
        self.popup.hide();
        self.omnibox.generation += 1;
        self.omnibox.sent = None;
    }

    /// Keys in the address field that the dropdown handles. Returns true if consumed.
    pub(super) fn omnibox_key(&mut self, key: u16) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
        };
        if key == VK_BACK.0 || key == VK_DELETE.0 {
            self.omnibox.deleting = true;
            return false;
        }
        if !self.popup.is_visible() {
            return false;
        }
        let rows = self.popup.rows().len();
        match key {
            k if k == VK_DOWN.0 || k == VK_UP.0 => {
                let current = self.popup.selected();
                let next = if k == VK_DOWN.0 {
                    (current + 1).min(rows.saturating_sub(1))
                } else {
                    current.saturating_sub(1)
                };
                self.select_row(next);
                true
            }
            k if k == VK_RETURN.0 && self.popup.selected() > 0 => {
                self.choose_row(self.popup.selected());
                true
            }
            k if k == VK_RETURN.0 => {
                // The first row is what Enter does with the text; the caller navigates.
                self.close_suggestions();
                false
            }
            k if k == VK_ESCAPE.0 => {
                // First Esc closes the dropdown and drops the completion; the next leaves.
                let typed = self.omnibox.typed.clone();
                self.close_suggestions();
                self.omnibox.shown = Some(typed.clone());
                self.address_bar
                    .set_text_selecting_from(&typed, typed.encode_utf16().count());
                true
            }
            _ => false,
        }
    }

    /// Highlights a row and shows where it goes in the field (the typed text for the first).
    fn select_row(&mut self, row: usize) {
        self.popup.select(row);
        let text = match self.popup.rows().get(row) {
            Some(r) if row > 0 => typed_form(&r.target).to_owned(),
            _ => self.omnibox.typed.clone(),
        };
        self.omnibox.shown = Some(text.clone());
        self.address_bar
            .set_text_selecting_from(&text, text.encode_utf16().count());
    }

    fn choose_row(&mut self, row: usize) {
        let Some(r) = self.popup.rows().get(row).cloned() else {
            return;
        };
        self.close_suggestions();
        let command = match r.kind {
            Kind::Tab(id) => Command::ActivateTab(id),
            Kind::Search => Command::Navigate(self.omnibox.typed.clone()),
            // The first row may be the inline completion: go where the field says.
            Kind::Url if row == 0 => Command::Navigate(self.address_bar.text()),
            Kind::Url | Kind::History => Command::Navigate(r.target),
        };
        self.execute(command);
    }

    /// Mouse over the dropdown (client pixels); `click` on button release.
    pub fn on_popup_mouse(&mut self, y: i32, click: bool) {
        let s = 96.0 / self.dpi() as f32;
        let row = suggestion_popup::row_at(y as f32 * s, self.popup.rows().len());
        self.popup.set_hover(row);
        if click && let Some(row) = row {
            self.choose_row(row);
        }
    }

    pub fn paint_popup(&mut self) {
        if let Err(e) = self.popup.paint(self.dark) {
            debug!(error = %e, "couldn't paint the suggestions");
        }
    }
}
