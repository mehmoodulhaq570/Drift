//! `drift://settings` in the app: applying changed settings, saving them, and posting them to
//! the page (ADR 0013).

use tracing::{debug, info};

use super::{App, download_folder};
use crate::{
    browser::{dispatcher::SettingsPost, navigation::SearchEngine, settings_page::Changes},
    models::{ImportBrowser, TabId},
    platform,
    services::worker::Job,
    storage::settings::Settings,
    tabs::manager::{SETTINGS_URL, WELCOME_URL},
    ui::{new_tab_page, settings_page},
};

impl App {
    pub(super) fn post_to_settings_page(&mut self, tab: TabId, post: SettingsPost) {
        let json = match post {
            SettingsPost::Current => {
                let folder = download_folder(&self.settings)
                    .map(|f| f.display().to_string())
                    .unwrap_or_default();
                settings_page::settings_json(&self.settings, &folder, self.paths.in_private)
            }
            SettingsPost::Rejected => settings_page::rejected_json().to_owned(),
            SettingsPost::Cleared { ok } => settings_page::cleared_json(ok).to_owned(),
        };
        if post == SettingsPost::Current {
            self.post_permissions(tab);
        }
        self.post_settings_json(tab, &json);
    }

    /// Posts to the settings or welcome page in `tab`; the engine checks the tab still shows it.
    fn post_settings_json(&mut self, tab: TabId, json: &str) {
        let Some(url) = self
            .browser
            .tabs()
            .get(tab)
            .and_then(|t| settings_page_url(&t.url))
        else {
            debug!(?tab, "settings page message dropped: page left");
            return;
        };
        match self.browser.post_json(tab, url, json) {
            Ok(true) => {}
            Ok(false) => debug!(?tab, "settings page message dropped: page left"),
            Err(e) => debug!(?tab, error = %e, "settings page message dropped"),
        }
    }

    /// A settings or welcome page asked which browsers have bookmarks (ADR 0021): the worker
    /// reads their files.
    pub(super) fn find_import_sources(&mut self, tab: TabId) {
        self.services.send(Job::ImportSources {
            tab,
            local_app_data: self.paths.local_app_data.clone(),
        });
    }

    pub(super) fn on_import_sources(
        &mut self,
        tab: TabId,
        sources: &[(ImportBrowser, Option<usize>)],
        default_browser: bool,
    ) {
        let json = settings_page::import_sources_json(sources, default_browser);
        self.post_settings_json(tab, &json);
    }

    /// An InPrivate window doesn't import: its bookmarks are the normal window's file, and its
    /// pages hide the button.
    pub(super) fn import_bookmarks(&mut self, tab: TabId, browser: ImportBrowser) {
        if self.paths.in_private {
            self.on_imported(tab, browser, None);
            return;
        }
        self.services.send(Job::ImportBookmarks {
            tab,
            browser,
            local_app_data: self.paths.local_app_data.clone(),
        });
    }

    pub(super) fn on_imported(&mut self, tab: TabId, browser: ImportBrowser, added: Option<usize>) {
        info!(?added, browser = browser.name(), "bookmark import finished");
        self.post_settings_json(tab, &settings_page::imported_json(browser, added));
    }

    /// From the settings page or a shortcut (Ctrl+Shift+B): apply, save, and show the result
    /// on every open settings page.
    pub(super) fn change_settings(&mut self, changes: Changes) {
        let new = changes.applied_to(&self.settings);
        if new != self.settings {
            let old = std::mem::replace(&mut self.settings, new);
            self.apply_settings(&old);
            // An InPrivate window's changes last until it closes (ADR 0018): settings.toml is
            // the normal window's, and it would write over them anyway.
            if !self.paths.in_private {
                self.services.send(Job::SaveSettings {
                    path: self.paths.settings.clone(),
                    settings: Box::new(self.settings.clone()),
                });
            }
        }
        let pages: Vec<TabId> = self
            .browser
            .tabs()
            .iter()
            .filter(|t| settings_page_url(&t.url).is_some() && t.lifecycle.has_view())
            .map(|t| t.id)
            .collect();
        for tab in pages {
            self.post_to_settings_page(tab, SettingsPost::Current);
        }
    }

    /// The folder picker returned a folder.
    pub fn on_download_folder_picked(&mut self, folder: std::path::PathBuf) {
        self.change_settings(Changes {
            download_folder: Some(Some(folder)),
            ..Changes::default()
        });
    }

    /// Makes what changed since `old` take effect now.
    fn apply_settings(&mut self, old: &Settings) {
        let new = &self.settings;
        let (theme, search, bar, folder) = (
            new.theme != old.theme,
            new.search_engine != old.search_engine,
            new.show_bookmark_bar != old.show_bookmark_bar,
            new.download_folder != old.download_folder,
        );
        let ask = (new.ask_where_to_save != old.ask_where_to_save).then_some(new.ask_where_to_save);
        let tracking =
            (new.tracking_prevention != old.tracking_prevention).then_some(new.tracking_prevention);
        if new.resource_preferences != old.resource_preferences {
            let prefs = new.resource_preferences.clone();
            info!(
                mode = ?prefs.mode,
                automatic = prefs.automatic_tab_suspension,
                never_sleep_sites = prefs.never_sleep_sites.len(),
                "resource preferences changed"
            );
            self.resources.set_preferences(prefs);
        }
        if theme {
            let theme = self.settings.theme;
            info!(?theme, "theme changed");
            self.browser.set_color_scheme(theme);
            self.apply_theme();
        }
        if search {
            let engine = SearchEngine::for_provider(self.settings.search_engine);
            info!(engine = engine.name(), "search engine changed");
            // New-tab pages opened from now on search there too (the worker writes the file).
            self.services.send(Job::WritePage {
                path: self.paths.pages.join(new_tab_page::FILE_NAME),
                html: new_tab_page::render(engine.template(), self.paths.in_private),
            });
            self.browser.set_search(engine);
        }
        if let Some(level) = tracking {
            info!(?level, "tracking prevention changed");
            self.browser.set_tracking_prevention(level);
        }
        if let Some(ask) = ask {
            info!(ask, "ask where to save changed");
            self.browser.set_ask_where_to_save(ask);
        }
        if folder && let Some(folder) = download_folder(&self.settings) {
            info!("download folder changed");
            self.browser.set_download_folder(&folder);
        }
        if bar {
            self.layout();
            platform::window::invalidate(self.hwnd, None);
        }
    }
}

/// The page URL if `url` is the settings or the welcome page, which take the same messages.
fn settings_page_url(url: &str) -> Option<&'static str> {
    [SETTINGS_URL, WELCOME_URL].into_iter().find(|&u| u == url)
}
