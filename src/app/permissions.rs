//! Site permissions in the window (ADR 0015): the popup under the address pill (a permission
//! prompt, or the site's info after a click on the lock) and the list on `drift://settings`.
//! The same popup shows the note after a crash (ADR 0019).

use tracing::debug;

use super::App;
use crate::{
    browser::{commands::Command, crash::CrashNotice},
    models::{TabId, origin_label, origin_of},
    tabs::manager::SETTINGS_URL,
    ui::{
        settings_page,
        site_popup::{Content, PopupHit, hit},
        url_display::{self, Security},
    },
};

impl App {
    /// The active page's origin, if it has one (the lock then opens the site's info).
    pub(super) fn active_origin(&self) -> Option<String> {
        let tab = self.browser.tabs().active()?;
        if tab.is_new_tab_page() {
            return None;
        }
        origin_of(&tab.url)
    }

    /// What the popup should show now: the site's info if it was opened for the active tab,
    /// else the active tab's permission prompt. Nothing while Drift is in the background or in
    /// full screen.
    fn site_popup_content(&self) -> Option<Content> {
        if !self.window_active || self.fullscreen.is_some() {
            return None;
        }
        let active = self.browser.tabs().active()?;
        if self.site_info == Some(active.id)
            && let Some(origin) = self.active_origin()
        {
            return Some(Content::Info {
                site: origin_label(&origin).to_owned(),
                secure: url_display::describe(&active.url).security == Security::Secure,
                permissions: self
                    .browser
                    .permissions()
                    .site(&origin)
                    .map(|s| s.iter().map(|(&k, &v)| (k, v)).collect())
                    .unwrap_or_default(),
            });
        }
        if let Some(prompt) = self.browser.active_prompt() {
            return Some(Content::Prompt {
                site: origin_label(&prompt.origin).to_owned(),
                kinds: prompt.kinds.clone(),
            });
        }
        self.crash_notice.map(|notice| Content::Crash {
            offer_restore: notice == CrashNotice::OfferRestore,
        })
    }

    /// The crash note's Restore button: the tabs of the run that crashed open (ADR 0019).
    fn restore_crashed_session(&mut self) {
        self.crash_notice = None;
        if let Some(session) = self.crashed_session.take() {
            self.browser.restore_session(&session);
            self.apply_effects();
        }
        self.sync_site_popup();
    }

    fn dismiss_crash_notice(&mut self) {
        self.crash_notice = None;
        self.crashed_session = None;
        self.sync_site_popup();
    }

    /// Shows, moves or hides the popup to match the active tab. Cheap when nothing changed.
    pub(super) fn sync_site_popup(&mut self) {
        let active = self.browser.tabs().active_id();
        if self.site_info.is_some() && (self.site_info != active || self.active_origin().is_none())
        {
            self.site_info = None;
        }
        let content = self.site_popup_content();
        let pill = self.chrome_layout().toolbar.address;
        let dpi = self.dpi();
        self.site_popup.show(self.hwnd, content, pill, dpi);
    }

    /// The lock was clicked: opens or closes the site's info.
    pub(super) fn toggle_site_info(&mut self) {
        let active = self.browser.tabs().active_id();
        self.site_info = if self.site_info.is_some() {
            None
        } else {
            active
        };
        self.close_suggestions();
        self.hide_downloads();
        self.sync_site_popup();
    }

    pub(super) fn close_site_info(&mut self) {
        if self.site_info.take().is_some() {
            self.sync_site_popup();
        }
    }

    /// Mouse over the popup (client pixels); `click` on button release.
    pub fn on_site_popup_mouse(&mut self, x: i32, y: i32, click: bool) {
        let Some(content) = self.site_popup.content().cloned() else {
            return;
        };
        let s = self.dip_scale();
        let target = hit(&content, x as f32 * s, y as f32 * s);
        self.site_popup.set_hover(target);
        let Some(target) = target.filter(|_| click) else {
            return;
        };
        if matches!(content, Content::Crash { .. }) {
            match target {
                PopupHit::Restore => self.restore_crashed_session(),
                _ => self.dismiss_crash_notice(),
            }
            return;
        }
        let info = matches!(content, Content::Info { .. });
        let origin = self.active_origin();
        let command = match (target, origin) {
            (PopupHit::Close, _) if info => {
                self.close_site_info();
                return;
            }
            (PopupHit::Close, _) => Command::DismissPermission,
            (PopupHit::Allow, _) => Command::AnswerPermission { allow: true },
            (PopupHit::Block, _) => Command::AnswerPermission { allow: false },
            (PopupHit::Set(kind, state), Some(origin)) => Command::SetSitePermission {
                origin,
                kind,
                state: Some(state),
            },
            (PopupHit::Forget(kind), Some(origin)) => Command::SetSitePermission {
                origin,
                kind,
                state: None,
            },
            (PopupHit::ResetAll, Some(origin)) => Command::ResetSitePermissions(origin),
            (PopupHit::Settings, _) => {
                self.site_info = None;
                Command::OpenSettings
            }
            (PopupHit::Set(..) | PopupHit::Forget(_) | PopupHit::ResetAll, None)
            | (PopupHit::Restore, _) => return,
        };
        self.execute(command);
    }

    pub fn on_site_popup_leave(&mut self) {
        self.site_popup.set_hover(None);
    }

    pub fn paint_site_popup(&mut self) {
        if let Err(e) = self.site_popup.paint(self.dark) {
            debug!(error = %e, "couldn't paint the site popup");
        }
    }

    /// The stored permissions changed: open settings pages show the new list.
    pub(super) fn on_site_permissions_changed(&mut self) {
        let pages: Vec<TabId> = self
            .browser
            .tabs()
            .iter()
            .filter(|t| t.url == SETTINGS_URL && t.lifecycle.has_view())
            .map(|t| t.id)
            .collect();
        for tab in pages {
            self.post_permissions(tab);
        }
    }

    pub(super) fn post_permissions(&mut self, tab: TabId) {
        let json = settings_page::permissions_json(self.browser.permissions().sites());
        match self.browser.post_json(tab, SETTINGS_URL, &json) {
            Ok(true) => {}
            Ok(false) => debug!(?tab, "settings page message dropped: page left"),
            Err(e) => debug!(?tab, error = %e, "settings page message dropped"),
        }
    }
}
