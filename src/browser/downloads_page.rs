//! What `drift://downloads` may ask of Drift (ADR 0014, same checks as ADR 0009). Requests are
//! parsed into a closed set with bounded sizes; anything else is ignored. Files are named by
//! their row in the list, never by path, so the page can't open other files.

use serde::Deserialize;

use crate::models::DownloadId;

/// Rows removed at once (the page sends what's selected, at most the whole list).
const MAX_REMOVE: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageRequest {
    /// The page has loaded (or wants a fresh list).
    List,
    /// Controls for a download of this run, by its key.
    Pause(DownloadId),
    Resume(DownloadId),
    Cancel(DownloadId),
    /// Keep or discard a finished dangerous download (ADR 0016).
    Keep(DownloadId),
    Discard(DownloadId),
    /// Open the file of the download in this row, or show it in its folder.
    Open {
        id: i64,
        show: bool,
    },
    Remove(Vec<i64>),
    Clear,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Message {
    // Struct variants, so that unknown fields are refused here too.
    List {},
    Pause { key: u64 },
    Resume { key: u64 },
    Cancel { key: u64 },
    Keep { key: u64 },
    Discard { key: u64 },
    Open { id: i64 },
    Show { id: i64 },
    Remove { ids: Vec<i64> },
    Clear {},
}

pub fn parse(json: &str) -> Option<PageRequest> {
    Some(match serde_json::from_str(json).ok()? {
        Message::List {} => PageRequest::List,
        Message::Pause { key } => PageRequest::Pause(DownloadId(key)),
        Message::Resume { key } => PageRequest::Resume(DownloadId(key)),
        Message::Cancel { key } => PageRequest::Cancel(DownloadId(key)),
        Message::Keep { key } => PageRequest::Keep(DownloadId(key)),
        Message::Discard { key } => PageRequest::Discard(DownloadId(key)),
        Message::Open { id } => PageRequest::Open { id, show: false },
        Message::Show { id } => PageRequest::Open { id, show: true },
        Message::Remove { ids } if !ids.is_empty() && ids.len() <= MAX_REMOVE => {
            PageRequest::Remove(ids)
        }
        Message::Remove { .. } => return None,
        Message::Clear {} => PageRequest::Clear,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_requests() {
        assert_eq!(parse(r#"{"type":"list"}"#), Some(PageRequest::List));
        assert_eq!(
            parse(r#"{"type":"pause","key":3}"#),
            Some(PageRequest::Pause(DownloadId(3)))
        );
        assert_eq!(
            parse(r#"{"type":"show","id":9}"#),
            Some(PageRequest::Open { id: 9, show: true })
        );
        assert_eq!(
            parse(r#"{"type":"remove","ids":[1,2]}"#),
            Some(PageRequest::Remove(vec![1, 2]))
        );
    }

    #[test]
    fn refuses_paths_unknown_fields_and_empty_removes() {
        for json in [
            r#"{"type":"open","path":"C:\\Windows\\notepad.exe"}"#,
            r#"{"type":"open","id":1,"path":"x"}"#,
            r#"{"type":"list","x":1}"#,
            r#"{"type":"remove","ids":[]}"#,
            r#"{"type":"pause","key":-1}"#,
            r#"{"type":"run"}"#,
        ] {
            assert_eq!(parse(json), None, "{json}");
        }
    }
}
