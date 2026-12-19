//! What `drift://settings` may ask of Drift (ADR 0013, same checks as ADR 0009). A change names
//! only the settings it changes, so two settings tabs can't undo each other's other changes.
//! Unknown settings and values are refused; the never-sleep list is bounded and cleaned up.
//! drift://welcome sends the same messages (ADR 0021).

use std::path::PathBuf;

use serde::Deserialize;

use crate::{
    models::{
        ClearData, ImportBrowser, PermissionKind, PermissionState, ResourceMode, SearchProvider,
        Startup, Theme, TrackingPrevention, origin_of,
    },
    storage::settings::Settings,
};

/// Entries in the never-sleep list.
pub const MAX_SITES: usize = 500;
/// A site may be typed as a full address.
const MAX_SITE_LEN: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageRequest {
    /// The page has loaded and wants the current settings.
    Get,
    Change(Changes),
    /// "Change…" next to the download folder: Drift asks for a folder itself, so the page never
    /// names a path.
    ChooseDownloadFolder,
    /// A site's permission from the "Site permissions" list; `None` = ask.
    SetPermission {
        origin: String,
        kind: PermissionKind,
        state: Option<PermissionState>,
    },
    /// "Reset" next to a site in that list.
    ResetPermissions {
        origin: String,
    },
    /// "Clear data" in "Clear browsing data" (ADR 0017).
    ClearData {
        what: ClearData,
        range: ClearRange,
    },
    /// Which browsers have bookmarks to import (ADR 0021).
    ImportSources,
    /// "Import" next to a browser.
    ImportBookmarks(ImportBrowser),
    /// "Make default": Windows' Default apps page.
    OpenDefaultApps,
    /// "Done" on drift://welcome: the tab goes to the new-tab page.
    Done,
}

/// "Time range" in "Clear browsing data".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClearRange {
    Hour,
    Day,
    Week,
    Month,
    All,
}

impl ClearRange {
    /// The start of the range, in Unix milliseconds; 0 for all time.
    pub fn since(self, now: i64) -> i64 {
        const HOUR: i64 = 60 * 60 * 1000;
        let span = match self {
            Self::Hour => HOUR,
            Self::Day => 24 * HOUR,
            Self::Week => 7 * 24 * HOUR,
            Self::Month => 30 * 24 * HOUR,
            Self::All => return 0,
        };
        (now - span).max(0)
    }
}

/// Settings to change; `None` keeps the current value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Changes {
    pub startup: Option<Startup>,
    pub theme: Option<Theme>,
    pub search_engine: Option<SearchProvider>,
    pub show_bookmark_bar: Option<bool>,
    pub ask_where_to_save: Option<bool>,
    pub tracking_prevention: Option<TrackingPrevention>,
    pub mode: Option<ResourceMode>,
    pub automatic_tab_suspension: Option<bool>,
    pub protect_pinned_tabs: Option<bool>,
    pub protect_audio_tabs: Option<bool>,
    pub never_sleep_sites: Option<Vec<String>>,
    /// `Some(None)` goes back to the Windows Downloads folder. Not from the page's JSON: only
    /// the folder picker sets a folder.
    #[serde(skip)]
    pub download_folder: Option<Option<PathBuf>>,
}

impl Changes {
    /// `settings` with these changes made.
    pub fn applied_to(self, settings: &Settings) -> Settings {
        let mut s = settings.clone();
        let r = &mut s.resource_preferences;
        s.startup = self.startup.unwrap_or(s.startup);
        s.theme = self.theme.unwrap_or(s.theme);
        s.search_engine = self.search_engine.unwrap_or(s.search_engine);
        s.show_bookmark_bar = self.show_bookmark_bar.unwrap_or(s.show_bookmark_bar);
        s.ask_where_to_save = self.ask_where_to_save.unwrap_or(s.ask_where_to_save);
        s.tracking_prevention = self.tracking_prevention.unwrap_or(s.tracking_prevention);
        r.mode = self.mode.unwrap_or(r.mode);
        r.automatic_tab_suspension = self
            .automatic_tab_suspension
            .unwrap_or(r.automatic_tab_suspension);
        r.protect_pinned_tabs = self.protect_pinned_tabs.unwrap_or(r.protect_pinned_tabs);
        r.protect_audio_tabs = self.protect_audio_tabs.unwrap_or(r.protect_audio_tabs);
        if let Some(sites) = self.never_sleep_sites {
            r.never_sleep_sites = sites;
        }
        if let Some(folder) = self.download_folder {
            s.download_folder = folder;
        }
        s
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Message {
    // A struct variant, so that unknown fields are refused here too.
    Get {},
    Change {
        changes: Changes,
    },
    ChooseDownloadFolder {},
    ResetDownloadFolder {},
    #[serde(rename_all = "camelCase")]
    SetPermission {
        origin: String,
        kind: String,
        state: String,
    },
    #[serde(rename_all = "camelCase")]
    ResetPermissions {
        origin: String,
    },
    ClearData {
        range: ClearRange,
        history: bool,
        cookies: bool,
        cache: bool,
        downloads: bool,
    },
    ImportSources {},
    ImportBookmarks {
        browser: ImportBrowser,
    },
    OpenDefaultApps {},
    Done {},
}

/// `origin` if it is one, written the way Drift stores it.
fn checked_origin(origin: String) -> Option<String> {
    (origin_of(&origin).as_deref() == Some(origin.as_str())).then_some(origin)
}

/// The request in a page message, or `None` for anything malformed or too large.
pub fn parse(json: &str) -> Option<PageRequest> {
    match serde_json::from_str(json).ok()? {
        Message::Get {} => Some(PageRequest::Get),
        Message::ImportSources {} => Some(PageRequest::ImportSources),
        Message::ImportBookmarks { browser } => Some(PageRequest::ImportBookmarks(browser)),
        Message::OpenDefaultApps {} => Some(PageRequest::OpenDefaultApps),
        Message::Done {} => Some(PageRequest::Done),
        Message::ChooseDownloadFolder {} => Some(PageRequest::ChooseDownloadFolder),
        Message::ResetDownloadFolder {} => Some(PageRequest::Change(Changes {
            download_folder: Some(None),
            ..Changes::default()
        })),
        Message::SetPermission {
            origin,
            kind,
            state,
        } => Some(PageRequest::SetPermission {
            origin: checked_origin(origin)?,
            kind: PermissionKind::from_key(&kind)?,
            state: match state.as_str() {
                "ask" => None,
                other => Some(PermissionState::from_key(other)?),
            },
        }),
        Message::ResetPermissions { origin } => Some(PageRequest::ResetPermissions {
            origin: checked_origin(origin)?,
        }),
        Message::ClearData {
            range,
            history,
            cookies,
            cache,
            downloads,
        } => {
            let what = ClearData {
                history,
                cookies,
                cache,
                downloads,
            };
            (!what.is_empty()).then_some(PageRequest::ClearData { what, range })
        }
        Message::Change { mut changes } => {
            if let Some(sites) = changes.never_sleep_sites.take() {
                changes.never_sleep_sites = Some(clean_sites(sites)?);
            }
            Some(PageRequest::Change(changes))
        }
    }
}

/// Trims entries, drops empty ones and repeats (case ignored); `None` if the list is too long.
fn clean_sites(sites: Vec<String>) -> Option<Vec<String>> {
    if sites.len() > MAX_SITES || sites.iter().any(|s| s.len() > MAX_SITE_LEN) {
        return None;
    }
    let mut out: Vec<String> = Vec::with_capacity(sites.len());
    for site in sites {
        let site = site.trim();
        if !site.is_empty() && !out.iter().any(|s| s.eq_ignore_ascii_case(site)) {
            out.push(site.to_owned());
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_and_welcome_requests_name_a_known_browser_and_nothing_else() {
        assert_eq!(
            parse(r#"{"type":"importSources"}"#),
            Some(PageRequest::ImportSources)
        );
        assert_eq!(
            parse(r#"{"type":"importBookmarks","browser":"edge"}"#),
            Some(PageRequest::ImportBookmarks(ImportBrowser::Edge))
        );
        assert_eq!(
            parse(r#"{"type":"importBookmarks","browser":"firefox"}"#),
            None
        );
        assert_eq!(
            parse(r#"{"type":"importBookmarks","browser":"chrome","path":"C:\\x"}"#),
            None
        );
        assert_eq!(
            parse(r#"{"type":"openDefaultApps"}"#),
            Some(PageRequest::OpenDefaultApps)
        );
        assert_eq!(parse(r#"{"type":"done"}"#), Some(PageRequest::Done));
    }

    #[test]
    fn clear_data_needs_a_known_range_and_something_to_clear() {
        assert_eq!(
            parse(
                r#"{"type":"clearData","range":"week","history":true,"cookies":false,"cache":false,"downloads":false}"#
            ),
            Some(PageRequest::ClearData {
                what: ClearData {
                    history: true,
                    ..ClearData::default()
                },
                range: ClearRange::Week
            })
        );
        for json in [
            r#"{"type":"clearData","range":"all","history":false,"cookies":false,"cache":false,"downloads":false}"#,
            r#"{"type":"clearData","range":"year","history":true,"cookies":false,"cache":false,"downloads":false}"#,
            r#"{"type":"clearData","range":"all","history":true}"#,
        ] {
            assert_eq!(parse(json), None, "{json}");
        }
        assert_eq!(ClearRange::All.since(5_000_000), 0);
        assert_eq!(ClearRange::Hour.since(5_000_000), 5_000_000 - 3_600_000);
        assert_eq!(ClearRange::Month.since(1_000), 0);
        assert_eq!(
            parse(r#"{"type":"change","changes":{"trackingPrevention":"strict"}}"#),
            Some(PageRequest::Change(Changes {
                tracking_prevention: Some(TrackingPrevention::Strict),
                ..Changes::default()
            }))
        );
    }

    #[test]
    fn reads_requests() {
        assert_eq!(parse(r#"{"type":"get"}"#), Some(PageRequest::Get));
        assert_eq!(
            parse(r#"{"type":"change","changes":{"theme":"dark","searchEngine":"duck_duck_go"}}"#),
            Some(PageRequest::Change(Changes {
                theme: Some(Theme::Dark),
                search_engine: Some(SearchProvider::DuckDuckGo),
                ..Changes::default()
            }))
        );
    }

    #[test]
    fn refuses_unknown_settings_values_and_fields() {
        for json in [
            r#"{"type":"get","x":1}"#,
            r#"{"type":"change","changes":{"theme":"pink"}}"#,
            r#"{"type":"change","changes":{"homepage":"https://a.test"}}"#,
            r#"{"type":"change","changes":{"showBookmarkBar":"yes"}}"#,
            r#"{"type":"change","changes":{"downloadFolder":"C:\\Windows"}}"#,
            r#"{"type":"change"}"#,
            r#"{"type":"reset"}"#,
            "not json",
        ] {
            assert_eq!(parse(json), None, "{json}");
        }
    }

    #[test]
    fn cleans_up_and_bounds_the_never_sleep_list() {
        let request = parse(
            r#"{"type":"change","changes":{"neverSleepSites":[" youtube.com ","","YouTube.com","music.test"]}}"#,
        );
        let Some(PageRequest::Change(changes)) = request else {
            panic!("not a change: {request:?}");
        };
        assert_eq!(
            changes.never_sleep_sites,
            Some(vec!["youtube.com".to_owned(), "music.test".to_owned()])
        );
        let many = vec!["\"a.test\""; MAX_SITES + 1].join(",");
        let json = format!(r#"{{"type":"change","changes":{{"neverSleepSites":[{many}]}}}}"#);
        assert_eq!(parse(&json), None);
        let long = "a".repeat(MAX_SITE_LEN + 1);
        let json = format!(r#"{{"type":"change","changes":{{"neverSleepSites":["{long}"]}}}}"#);
        assert_eq!(parse(&json), None);
    }

    #[test]
    fn the_download_folder_is_chosen_or_reset_never_typed() {
        assert_eq!(
            parse(r#"{"type":"chooseDownloadFolder"}"#),
            Some(PageRequest::ChooseDownloadFolder)
        );
        let Some(PageRequest::Change(reset)) = parse(r#"{"type":"resetDownloadFolder"}"#) else {
            panic!("not a change");
        };
        let custom = Settings {
            download_folder: Some(PathBuf::from(r"D:\Files")),
            ..Settings::default()
        };
        assert_eq!(reset.applied_to(&custom).download_folder, None);
    }

    #[test]
    fn permission_changes_name_a_real_origin_kind_and_state() {
        assert_eq!(
            parse(
                r#"{"type":"setPermission","origin":"https://a.test","kind":"camera","state":"ask"}"#
            ),
            Some(PageRequest::SetPermission {
                origin: "https://a.test".into(),
                kind: PermissionKind::Camera,
                state: None,
            })
        );
        assert_eq!(
            parse(r#"{"type":"resetPermissions","origin":"http://a.test:8080"}"#),
            Some(PageRequest::ResetPermissions {
                origin: "http://a.test:8080".into()
            })
        );
        for json in [
            r#"{"type":"setPermission","origin":"https://A.test/x","kind":"camera","state":"allow"}"#,
            r#"{"type":"setPermission","origin":"https://a.test","kind":"teleport","state":"allow"}"#,
            r#"{"type":"setPermission","origin":"https://a.test","kind":"camera","state":"maybe"}"#,
            r#"{"type":"resetPermissions","origin":"file:///C:/"}"#,
        ] {
            assert_eq!(parse(json), None, "{json}");
        }
    }

    #[test]
    fn changes_keep_what_they_dont_name() {
        let before = Settings::default();
        let after = Changes {
            theme: Some(Theme::Light),
            mode: Some(ResourceMode::MemorySaver),
            ..Changes::default()
        }
        .applied_to(&before);
        assert_eq!(after.theme, Theme::Light);
        assert_eq!(after.resource_preferences.mode, ResourceMode::MemorySaver);
        assert_eq!(after.startup, before.startup);
        assert_eq!(after.show_bookmark_bar, before.show_bookmark_bar);
        assert_eq!(
            after.resource_preferences.protect_pinned_tabs,
            before.resource_preferences.protect_pinned_tabs
        );
        assert_eq!(Changes::default().applied_to(&before), before);
    }
}
