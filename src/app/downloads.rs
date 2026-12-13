//! Downloads in the window (ADR 0014): the toolbar button's flyout, opening files, and what is
//! posted to `drift://downloads`.

use tracing::debug;

use super::App;
use crate::{
    browser::commands::Command,
    models::{DownloadId, TabId},
    platform,
    services::downloads::DownloadRow,
    tabs::manager::DOWNLOADS_URL,
    ui::{
        downloads_flyout::{Action, FlyoutHit, hit},
        downloads_page,
    },
};

impl App {
    /// A download started or changed: the button, the flyout and open downloads pages follow.
    pub(super) fn on_download_changed(&mut self, id: DownloadId) {
        // One that finishes while the flyout shows it has been seen.
        if self.flyout.is_visible() {
            self.browser.mark_downloads_seen();
        }
        self.flyout.set_rows(self.browser.downloads().iter());
        self.invalidate_chrome();
        let Some(json) = self
            .browser
            .downloads()
            .get(id)
            .map(downloads_page::update_json)
        else {
            return;
        };
        for tab in self.downloads_pages() {
            self.post_downloads_json(tab, &json);
        }
    }

    /// The button was clicked (`toggle`), or a download started.
    pub(super) fn show_downloads(&mut self, toggle: bool) {
        if toggle && self.flyout.is_visible() {
            self.flyout.hide();
            return;
        }
        // A download starting while Drift is in the background or in full screen doesn't pop up.
        if !toggle && (!self.window_active || self.fullscreen.is_some()) {
            return;
        }
        let Some(button) = self.chrome_layout().toolbar.downloads else {
            return;
        };
        self.close_suggestions();
        self.browser.mark_downloads_seen();
        self.flyout.set_rows(self.browser.downloads().iter());
        self.flyout.show(self.hwnd, button, self.dpi());
        self.invalidate_chrome();
    }

    /// The Save dialog closed (`None`: cancelled, and so is the download).
    pub fn on_save_path_chosen(
        &mut self,
        request: crate::engine::SaveRequest,
        path: Option<std::path::PathBuf>,
    ) {
        self.browser.finish_save_as(request, path);
        self.apply_effects();
    }

    pub(super) fn hide_downloads(&mut self) {
        self.flyout.hide();
    }

    /// Mouse over the flyout (client pixels); `click` on button release.
    pub fn on_flyout_mouse(&mut self, x: i32, y: i32, click: bool) {
        let s = self.dip_scale();
        let target = hit(self.flyout.rows(), x as f32 * s, y as f32 * s);
        self.flyout.set_hover(target);
        if !click {
            return;
        }
        let command = match target {
            Some(FlyoutHit::Row(id)) => Command::OpenDownload(id),
            Some(FlyoutHit::Button(id, Action::Pause)) => Command::PauseDownload(id),
            Some(FlyoutHit::Button(id, Action::Resume)) => Command::ResumeDownload(id),
            Some(FlyoutHit::Button(id, Action::Cancel)) => Command::CancelDownload(id),
            Some(FlyoutHit::Button(id, Action::Show)) => Command::ShowDownload(id),
            Some(FlyoutHit::Button(id, Action::Keep)) => Command::KeepDownload(id),
            Some(FlyoutHit::Button(id, Action::Discard)) => Command::DiscardDownload(id),
            Some(FlyoutHit::SeeAll) => Command::OpenDownloads,
            None => return,
        };
        if matches!(
            command,
            Command::OpenDownload(_) | Command::ShowDownload(_) | Command::OpenDownloads
        ) {
            self.flyout.hide();
        }
        self.execute(command);
    }

    pub fn on_flyout_leave(&mut self) {
        self.flyout.set_hover(None);
    }

    pub fn paint_flyout(&mut self) {
        if let Err(e) = self.flyout.paint(self.dark) {
            debug!(error = %e, "couldn't paint the downloads flyout");
        }
    }

    /// Opens a downloaded file or shows it in its folder (on a shell thread).
    pub(super) fn open_file(&self, path: &str, show: bool) {
        let path = std::path::Path::new(path);
        if show {
            platform::shell::show_in_folder(path);
        } else {
            platform::shell::open(path);
        }
    }

    /// The list for the downloads page in `tab`.
    pub(super) fn on_downloads_list(&mut self, tab: TabId, rows: Option<Vec<DownloadRow>>) {
        let json = downloads_page::list_json(rows.as_deref(), self.browser.downloads());
        self.post_downloads_json(tab, &json);
    }

    fn downloads_pages(&self) -> Vec<TabId> {
        self.browser
            .tabs()
            .iter()
            .filter(|t| t.url == DOWNLOADS_URL && t.lifecycle.has_view())
            .map(|t| t.id)
            .collect()
    }

    fn post_downloads_json(&mut self, tab: TabId, json: &str) {
        match self.browser.post_json(tab, DOWNLOADS_URL, json) {
            Ok(true) => {}
            Ok(false) => debug!(?tab, "downloads page message dropped: page left"),
            Err(e) => debug!(?tab, error = %e, "downloads page message dropped"),
        }
    }
}
