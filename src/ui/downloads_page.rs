//! `drift://downloads`: the static page (`assets/pages/downloads.html`) and the JSON it is sent
//! (ADR 0014). Pure; the app posts the JSON to the page.

use std::{io, path::Path};

use serde::Serialize;

use super::new_tab_page::write_if_changed;
use crate::{
    browser::downloads::{Download, Downloads},
    models::{DownloadError, DownloadId, DownloadState},
    services::downloads::DownloadRow,
};

const PAGE: &str = include_str!("../../assets/pages/downloads.html");
pub const FILE_NAME: &str = "downloads.html";

pub fn install(folder: &Path) -> io::Result<()> {
    write_if_changed(folder, FILE_NAME, PAGE)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Live {
    key: u64,
    state: DownloadState,
    error: Option<DownloadError>,
    received: u64,
    total: Option<u64>,
    can_resume: bool,
    /// Finished but dangerous: the page offers Keep and Discard (ADR 0016).
    needs_decision: bool,
}

impl From<&Download> for Live {
    fn from(d: &Download) -> Self {
        Self {
            key: d.id.0,
            state: d.state,
            error: d.error,
            received: d.received,
            total: d.total,
            can_resume: d.can_resume,
            needs_decision: d.needs_decision(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item<'a> {
    #[serde(flatten)]
    row: &'a DownloadRow,
    can_resume: bool,
    needs_decision: bool,
}

/// The list from the database, with this run's downloads as they are right now (the database
/// has their state only from their last change). `None`: the list couldn't be read.
pub fn list_json(rows: Option<&[DownloadRow]>, live: &Downloads) -> String {
    #[derive(Serialize)]
    #[serde(tag = "type", rename_all = "lowercase")]
    enum Message<'a> {
        List { items: Vec<Item<'a>> },
        Unavailable,
    }
    let merged: Vec<DownloadRow>;
    let message = match rows {
        Some(rows) => {
            merged = rows
                .iter()
                .map(|row| {
                    let mut row = row.clone();
                    if let Some(d) = row.key.and_then(|k| live.get(DownloadId(k))) {
                        row.state = d.state;
                        row.error = d.error;
                        row.received = d.received;
                        row.total = d.total;
                    }
                    row
                })
                .collect();
            Message::List {
                items: merged
                    .iter()
                    .map(|row| {
                        let d = row.key.and_then(|k| live.get(DownloadId(k)));
                        Item {
                            row,
                            can_resume: d.is_some_and(|d| d.can_resume),
                            needs_decision: d.is_some_and(Download::needs_decision),
                        }
                    })
                    .collect(),
            }
        }
        None => Message::Unavailable,
    };
    // Serializing strings, numbers and enums into a String can't fail.
    serde_json::to_string(&message).unwrap_or_default()
}

/// One of this run's downloads changed.
pub fn update_json(download: &Download) -> String {
    #[derive(Serialize)]
    struct Message {
        r#type: &'static str,
        item: Live,
    }
    serde_json::to_string(&Message {
        r#type: "update",
        item: Live::from(download),
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TabId;

    fn row(id: i64, key: Option<u64>, state: DownloadState) -> DownloadRow {
        DownloadRow {
            id,
            key,
            url: "https://a.test/f.zip".into(),
            path: r"C:\Downloads\f.zip".into(),
            file_name: "f.zip".into(),
            state,
            error: None,
            received: 0,
            total: Some(100),
            started: 1,
            ended: None,
        }
    }

    #[test]
    fn this_runs_rows_show_their_live_state() {
        let mut live = Downloads::default();
        live.started(Download {
            id: DownloadId(4),
            tab: TabId(1),
            url: "https://a.test/f.zip".into(),
            path: r"C:\Downloads\f.zip".into(),
            total: Some(100),
            received: 0,
            state: DownloadState::InProgress,
            error: None,
            can_resume: false,
            keep_as: None,
        });
        live.changed(DownloadId(4), DownloadState::Paused, None, true, 40);
        let rows = [
            row(9, Some(4), DownloadState::InProgress),
            row(8, None, DownloadState::Completed),
        ];
        let json: serde_json::Value = serde_json::from_str(&list_json(Some(&rows), &live)).unwrap();
        assert_eq!(json["type"], "list");
        let items = json["items"].as_array().unwrap();
        assert_eq!(items[0]["state"], "paused");
        assert_eq!(items[0]["received"], 40);
        assert_eq!(items[0]["canResume"], true);
        assert_eq!(items[0]["fileName"], "f.zip");
        assert_eq!(items[1]["key"], serde_json::Value::Null);
        assert_eq!(items[1]["state"], "completed");
        assert_eq!(list_json(None, &live), r#"{"type":"unavailable"}"#);
        let update: serde_json::Value =
            serde_json::from_str(&update_json(live.get(DownloadId(4)).unwrap())).unwrap();
        assert_eq!(update["item"]["key"], 4);
    }
}
