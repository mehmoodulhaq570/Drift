//! A fake [`Engine`] for dispatcher tests: records every call and lets the test decide when the
//! engine is ready and which operations fail.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use super::{
    Engine, EngineError, NewWindowRequest, PermissionAnswer, PermissionRequest, SaveRequest,
};
use crate::models::{
    ClearData, DownloadId, EngineProcess, PermissionKind, PermissionState, ProcessKind, Rect,
    TabId, Theme, TrackingPrevention,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    CreateView(TabId),
    AdoptNewWindow(NewWindowRequest, TabId),
    DestroyView(TabId),
    SetVisible(TabId, bool),
    Navigate(TabId, String),
    ShowHtml(TabId),
    GoBack(TabId),
    GoForward(TabId),
    Reload(TabId, bool),
    Stop(TabId),
    SetBounds(TabId, Rect),
    Focus(TabId),
    FocusFrom(TabId, bool),
    SetLowMemory(TabId, bool),
    TrySuspend(TabId),
    Resume(TabId),
    SetMuted(TabId, bool),
    SetZoom(TabId, u16),
    Find(TabId),
    Print(TabId),
    ColorScheme(Theme),
    DownloadFolder(PathBuf),
    PauseDownload(DownloadId),
    ResumeDownload(DownloadId),
    CancelDownload(DownloadId),
    AnswerPermission(PermissionRequest, PermissionAnswer),
    AskWhereToSave(bool),
    TrackingPrevention(TrackingPrevention),
    ClearBrowsingData(ClearData, Option<i64>),
    FinishSaveAs(SaveRequest, Option<PathBuf>),
    SitePermission(String, PermissionKind, Option<PermissionState>),
    PostJson(TabId, String),
    CloseAll,
}

#[derive(Default)]
struct State {
    calls: Vec<Call>,
    /// `create_view` / `adopt_new_window` fail with `NotReady` until set.
    ready: bool,
    fail_adopt: bool,
}

/// Cheap handle shared between the test and the engine it handed to the dispatcher.
#[derive(Clone, Default)]
pub struct FakeEngine(Rc<RefCell<State>>);

impl FakeEngine {
    pub fn ready() -> Self {
        let engine = Self::default();
        engine.set_ready(true);
        engine
    }

    pub fn set_ready(&self, ready: bool) {
        self.0.borrow_mut().ready = ready;
    }

    pub fn fail_adopt(&self) {
        self.0.borrow_mut().fail_adopt = true;
    }

    /// Calls recorded since the last `take_calls`.
    pub fn take_calls(&self) -> Vec<Call> {
        std::mem::take(&mut self.0.borrow_mut().calls)
    }

    fn record(&self, call: Call) {
        self.0.borrow_mut().calls.push(call);
    }

    fn check_ready(&self) -> Result<(), EngineError> {
        if self.0.borrow().ready {
            Ok(())
        } else {
            Err(EngineError::NotReady)
        }
    }
}

impl Engine for FakeEngine {
    fn create_view(&mut self, tab: TabId, _bounds: Rect) -> Result<(), EngineError> {
        self.check_ready()?;
        self.record(Call::CreateView(tab));
        Ok(())
    }

    fn adopt_new_window(
        &mut self,
        request: NewWindowRequest,
        tab: TabId,
        _bounds: Rect,
    ) -> Result<(), EngineError> {
        self.check_ready()?;
        if self.0.borrow().fail_adopt {
            return Err(EngineError::UnknownRequest);
        }
        self.record(Call::AdoptNewWindow(request, tab));
        Ok(())
    }

    fn destroy_view(&mut self, tab: TabId) {
        self.record(Call::DestroyView(tab));
    }

    fn set_visible(&mut self, tab: TabId, visible: bool) -> Result<(), EngineError> {
        self.record(Call::SetVisible(tab, visible));
        Ok(())
    }

    fn navigate(&mut self, tab: TabId, url: &str) -> Result<(), EngineError> {
        self.record(Call::Navigate(tab, url.to_owned()));
        Ok(())
    }

    fn show_html(&mut self, tab: TabId, _html: &str) -> Result<(), EngineError> {
        self.record(Call::ShowHtml(tab));
        Ok(())
    }

    fn go_back(&mut self, tab: TabId) -> Result<(), EngineError> {
        self.record(Call::GoBack(tab));
        Ok(())
    }

    fn go_forward(&mut self, tab: TabId) -> Result<(), EngineError> {
        self.record(Call::GoForward(tab));
        Ok(())
    }

    fn reload(&mut self, tab: TabId, bypass_cache: bool) -> Result<(), EngineError> {
        self.record(Call::Reload(tab, bypass_cache));
        Ok(())
    }

    fn stop(&mut self, tab: TabId) -> Result<(), EngineError> {
        self.record(Call::Stop(tab));
        Ok(())
    }

    fn set_bounds(&mut self, tab: TabId, bounds: Rect) -> Result<(), EngineError> {
        self.record(Call::SetBounds(tab, bounds));
        Ok(())
    }

    fn focus(&mut self, tab: TabId) -> Result<(), EngineError> {
        self.record(Call::Focus(tab));
        Ok(())
    }

    fn focus_from(&mut self, tab: TabId, forward: bool) -> Result<(), EngineError> {
        self.record(Call::FocusFrom(tab, forward));
        Ok(())
    }

    fn set_low_memory(&mut self, tab: TabId, low: bool) -> Result<(), EngineError> {
        self.record(Call::SetLowMemory(tab, low));
        Ok(())
    }

    fn try_suspend(&mut self, tab: TabId) -> Result<(), EngineError> {
        self.record(Call::TrySuspend(tab));
        Ok(())
    }

    fn resume(&mut self, tab: TabId) -> Result<(), EngineError> {
        self.record(Call::Resume(tab));
        Ok(())
    }

    fn set_muted(&mut self, tab: TabId, muted: bool) -> Result<(), EngineError> {
        self.record(Call::SetMuted(tab, muted));
        Ok(())
    }

    fn set_zoom(&mut self, tab: TabId, percent: u16) -> Result<(), EngineError> {
        self.record(Call::SetZoom(tab, percent));
        Ok(())
    }

    fn find(&mut self, tab: TabId) -> Result<(), EngineError> {
        self.record(Call::Find(tab));
        Ok(())
    }

    fn print(&mut self, tab: TabId) -> Result<(), EngineError> {
        self.record(Call::Print(tab));
        Ok(())
    }

    fn set_color_scheme(&mut self, theme: Theme) -> Result<(), EngineError> {
        self.record(Call::ColorScheme(theme));
        Ok(())
    }

    fn set_download_folder(&mut self, folder: &Path) -> Result<(), EngineError> {
        self.record(Call::DownloadFolder(folder.to_owned()));
        Ok(())
    }

    fn pause_download(&mut self, id: DownloadId) -> Result<(), EngineError> {
        self.record(Call::PauseDownload(id));
        Ok(())
    }

    fn resume_download(&mut self, id: DownloadId) -> Result<(), EngineError> {
        self.record(Call::ResumeDownload(id));
        Ok(())
    }

    fn cancel_download(&mut self, id: DownloadId) -> Result<(), EngineError> {
        self.record(Call::CancelDownload(id));
        Ok(())
    }

    fn set_tracking_prevention(&mut self, level: TrackingPrevention) -> Result<(), EngineError> {
        self.record(Call::TrackingPrevention(level));
        Ok(())
    }

    fn clear_browsing_data(
        &mut self,
        what: ClearData,
        since: Option<i64>,
    ) -> Result<(), EngineError> {
        self.record(Call::ClearBrowsingData(what, since));
        Ok(())
    }

    fn set_ask_where_to_save(&mut self, ask: bool) {
        self.record(Call::AskWhereToSave(ask));
    }

    fn finish_save_as(&mut self, request: SaveRequest, path: Option<&Path>) {
        self.record(Call::FinishSaveAs(request, path.map(Path::to_owned)));
    }

    fn answer_permission(&mut self, request: PermissionRequest, answer: PermissionAnswer) {
        self.record(Call::AnswerPermission(request, answer));
    }

    fn set_site_permission(
        &mut self,
        origin: &str,
        kind: PermissionKind,
        state: Option<PermissionState>,
    ) {
        self.record(Call::SitePermission(origin.to_owned(), kind, state));
    }

    fn post_json(
        &mut self,
        tab: TabId,
        _expected_url: &str,
        json: &str,
    ) -> Result<bool, EngineError> {
        self.record(Call::PostJson(tab, json.to_owned()));
        Ok(true)
    }

    fn parent_window_moved(&mut self) {}

    fn close_all(&mut self) {
        self.record(Call::CloseAll);
    }

    /// A browser process once the engine is ready, nothing before.
    fn processes(&self) -> Vec<EngineProcess> {
        if self.0.borrow().ready {
            vec![EngineProcess {
                pid: 100,
                kind: ProcessKind::Browser,
            }]
        } else {
            Vec::new()
        }
    }
}
