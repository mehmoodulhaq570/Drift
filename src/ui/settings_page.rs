//! `drift://settings`: the static page (`assets/pages/settings.html`) and the JSON it is sent
//! (ADR 0013). Pure; the app posts the JSON to the page.

use std::{io, path::Path};

use serde::Serialize;

use super::new_tab_page::write_if_changed;
use crate::{
    browser::permissions::Sites,
    models::{
        PermissionKind, PermissionState, ResourceMode, SearchProvider, Startup, Theme,
        TrackingPrevention, origin_label,
    },
    storage::settings::Settings,
};

const PAGE: &str = include_str!("../../assets/pages/settings.html");
pub const FILE_NAME: &str = "settings.html";

/// Writes the page into `folder` unless it is already up to date.
pub fn install(folder: &Path) -> io::Result<()> {
    write_if_changed(folder, FILE_NAME, PAGE)
}

/// The current settings, in the shape the page sends changes in, plus the folder downloads go to
/// (`download_folder`: the setting or the Windows Downloads folder), which the page only shows.
/// `in_private`: the page says changes aren't saved.
pub fn settings_json(settings: &Settings, download_folder: &str, in_private: bool) -> String {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Flat<'a> {
        startup: Startup,
        theme: Theme,
        search_engine: SearchProvider,
        show_bookmark_bar: bool,
        ask_where_to_save: bool,
        tracking_prevention: TrackingPrevention,
        mode: ResourceMode,
        automatic_tab_suspension: bool,
        protect_pinned_tabs: bool,
        protect_audio_tabs: bool,
        never_sleep_sites: &'a [String],
        download_folder: &'a str,
        custom_download_folder: bool,
        in_private: bool,
    }
    #[derive(Serialize)]
    struct Message<'a> {
        r#type: &'static str,
        settings: Flat<'a>,
    }
    let r = &settings.resource_preferences;
    let message = Message {
        r#type: "settings",
        settings: Flat {
            startup: settings.startup,
            theme: settings.theme,
            search_engine: settings.search_engine,
            show_bookmark_bar: settings.show_bookmark_bar,
            ask_where_to_save: settings.ask_where_to_save,
            tracking_prevention: settings.tracking_prevention,
            mode: r.mode,
            automatic_tab_suspension: r.automatic_tab_suspension,
            protect_pinned_tabs: r.protect_pinned_tabs,
            protect_audio_tabs: r.protect_audio_tabs,
            never_sleep_sites: &r.never_sleep_sites,
            download_folder,
            custom_download_folder: settings.download_folder.is_some(),
            in_private,
        },
    };
    // Serializing strings, enums and booleans into a String can't fail.
    serde_json::to_string(&message).unwrap_or_default()
}

/// Every site's stored permissions, for the "Site permissions" list (ADR 0015).
pub fn permissions_json(sites: &Sites) -> String {
    #[derive(Serialize)]
    struct Permission {
        kind: PermissionKind,
        name: &'static str,
        state: PermissionState,
    }
    #[derive(Serialize)]
    struct Site<'a> {
        origin: &'a str,
        label: &'a str,
        permissions: Vec<Permission>,
    }
    #[derive(Serialize)]
    struct Message<'a> {
        r#type: &'static str,
        sites: Vec<Site<'a>>,
    }
    let message = Message {
        r#type: "permissions",
        sites: sites
            .iter()
            .map(|(origin, kinds)| Site {
                origin,
                label: origin_label(origin),
                permissions: kinds
                    .iter()
                    .map(|(&kind, &state)| Permission {
                        kind,
                        name: kind.name(),
                        state,
                    })
                    .collect(),
            })
            .collect(),
    };
    // Strings, enums and lists of them always serialize.
    serde_json::to_string(&message).unwrap_or_default()
}

/// The change was refused (malformed); the page shows the settings it is sent next.
pub fn rejected_json() -> &'static str {
    r#"{"type":"rejected"}"#
}

/// "Clear browsing data" is done (or failed).
pub fn cleared_json(ok: bool) -> &'static str {
    if ok {
        r#"{"type":"cleared","ok":true}"#
    } else {
        r#"{"type":"cleared","ok":false}"#
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::settings_page::{PageRequest, parse};

    #[test]
    fn permissions_are_listed_by_site() {
        let mut sites = Sites::new();
        sites
            .entry("https://a.test".into())
            .or_default()
            .insert(PermissionKind::Camera, PermissionState::Allow);
        assert_eq!(
            permissions_json(&sites),
            r#"{"type":"permissions","sites":[{"origin":"https://a.test","label":"a.test","permissions":[{"kind":"camera","name":"Camera","state":"allow"}]}]}"#
        );
    }

    #[test]
    fn what_the_page_is_sent_reads_back_as_a_change_of_nothing() {
        let mut settings = Settings::default();
        settings.resource_preferences.never_sleep_sites = vec!["youtube.com".into()];
        let json = settings_json(&settings, r"C:\Users\a\Downloads", false);
        assert!(json.starts_with(r#"{"type":"settings","settings":{"startup":"restore","#));
        // The page sends changes in the same shape, so the same values change nothing. The
        // download folder and the InPrivate flag are only shown: they can't be sent back.
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["settings"]["downloadFolder"], r"C:\Users\a\Downloads");
        assert_eq!(value["settings"]["customDownloadFolder"], false);
        assert_eq!(value["settings"]["inPrivate"], false);
        let shown = value["settings"].as_object_mut().unwrap();
        shown.remove("downloadFolder");
        shown.remove("customDownloadFolder");
        shown.remove("inPrivate");
        let change = serde_json::json!({ "type": "change", "changes": value["settings"] });
        let Some(PageRequest::Change(changes)) = parse(&change.to_string()) else {
            panic!("not a change");
        };
        assert_eq!(changes.applied_to(&settings), settings);
    }
}
