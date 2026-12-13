//! What `drift://bookmarks` may ask of Drift (ADR 0011, same checks as ADR 0009). The page's
//! messages are parsed into a closed set of requests with bounded sizes; anything else is
//! ignored. Changes become [`BookmarkWrite`]s; the worker answers every change with a new
//! snapshot, which the app posts to the page.

use serde::Deserialize;

use crate::services::bookmarks::BookmarkWrite;

/// Icons asked for at once (the page asks for the sites it shows).
pub const MAX_ICON_HOSTS: usize = 500;
/// Longer than any host name (253) and any title the page lets the user type.
const MAX_HOST_LEN: usize = 253;
const MAX_TITLE_LEN: usize = 4 * 1024;
/// Longer addresses can't be bookmarked anyway (`history::recordable_url`).
const MAX_URL_LEN: usize = 8 * 1024;
/// One delete covers at most this many bookmarks (the page sends what's selected).
const MAX_DELETE: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageRequest {
    /// The page has loaded and wants the whole tree.
    Tree,
    /// Icons for these sites; `id` is echoed in the reply.
    Icons { id: u64, hosts: Vec<String> },
    /// A change. `Add` and `Edit` carry the address as typed; the dispatcher completes it.
    Write(BookmarkWrite),
    /// Open a bookmark the page can't link to itself (`file://`).
    Open { url: String, new_tab: bool },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum Message {
    // A struct variant, so that unknown fields are refused here too.
    Tree {},
    Icons {
        id: u64,
        hosts: Vec<String>,
    },
    Add {
        parent: i64,
        title: String,
        url: String,
    },
    AddFolder {
        parent: i64,
        title: String,
    },
    Edit {
        id: i64,
        title: String,
        url: Option<String>,
    },
    Move {
        id: i64,
        parent: i64,
        index: usize,
    },
    Delete {
        ids: Vec<i64>,
    },
    Open {
        url: String,
        #[serde(rename = "newTab")]
        new_tab: bool,
    },
}

/// The request in `json`, or `None` if it isn't one this page may make.
pub fn parse(json: &str) -> Option<PageRequest> {
    let title_ok = |t: &str| t.len() <= MAX_TITLE_LEN;
    let url_ok = |u: &str| u.len() <= MAX_URL_LEN;
    Some(match serde_json::from_str::<Message>(json).ok()? {
        Message::Tree {} => PageRequest::Tree,
        Message::Icons { id, hosts }
            if hosts.len() <= MAX_ICON_HOSTS && hosts.iter().all(|h| h.len() <= MAX_HOST_LEN) =>
        {
            PageRequest::Icons { id, hosts }
        }
        Message::Add { parent, title, url } if title_ok(&title) && url_ok(&url) => {
            PageRequest::Write(BookmarkWrite::Add { parent, title, url })
        }
        Message::AddFolder { parent, title } if title_ok(&title) => {
            PageRequest::Write(BookmarkWrite::AddFolder { parent, title })
        }
        Message::Edit { id, title, url }
            if title_ok(&title) && url.as_deref().is_none_or(url_ok) =>
        {
            PageRequest::Write(BookmarkWrite::Edit { id, title, url })
        }
        Message::Move { id, parent, index } => {
            PageRequest::Write(BookmarkWrite::Move { id, parent, index })
        }
        Message::Delete { ids } if !ids.is_empty() && ids.len() <= MAX_DELETE => {
            PageRequest::Write(BookmarkWrite::Delete { ids })
        }
        Message::Open { url, new_tab } if url_ok(&url) => PageRequest::Open { url, new_tab },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_request() {
        assert_eq!(parse(r#"{"type":"tree"}"#), Some(PageRequest::Tree));
        assert_eq!(
            parse(r#"{"type":"icons","id":7,"hosts":["a.test"]}"#),
            Some(PageRequest::Icons {
                id: 7,
                hosts: vec!["a.test".into()]
            })
        );
        assert_eq!(
            parse(r#"{"type":"add","parent":1,"title":"A","url":"a.test"}"#),
            Some(PageRequest::Write(BookmarkWrite::Add {
                parent: 1,
                title: "A".into(),
                url: "a.test".into()
            }))
        );
        assert_eq!(
            parse(r#"{"type":"addFolder","parent":2,"title":"Work"}"#),
            Some(PageRequest::Write(BookmarkWrite::AddFolder {
                parent: 2,
                title: "Work".into()
            }))
        );
        assert_eq!(
            parse(r#"{"type":"edit","id":5,"title":"B","url":null}"#),
            Some(PageRequest::Write(BookmarkWrite::Edit {
                id: 5,
                title: "B".into(),
                url: None
            }))
        );
        assert_eq!(
            parse(r#"{"type":"move","id":5,"parent":2,"index":0}"#),
            Some(PageRequest::Write(BookmarkWrite::Move {
                id: 5,
                parent: 2,
                index: 0
            }))
        );
        assert_eq!(
            parse(r#"{"type":"delete","ids":[5,6]}"#),
            Some(PageRequest::Write(BookmarkWrite::Delete {
                ids: vec![5, 6]
            }))
        );
        assert_eq!(
            parse(r#"{"type":"open","url":"file:///C:/a.html","newTab":false}"#),
            Some(PageRequest::Open {
                url: "file:///C:/a.html".into(),
                new_tab: false
            })
        );
    }

    #[test]
    fn rejects_anything_else_and_oversized_requests() {
        let many_hosts = format!(
            r#"{{"type":"icons","id":1,"hosts":[{}]}}"#,
            vec![r#""a""#; MAX_ICON_HOSTS + 1].join(",")
        );
        let long_host = format!(
            r#"{{"type":"icons","id":1,"hosts":["{}"]}}"#,
            "a".repeat(MAX_HOST_LEN + 1)
        );
        let long_title = format!(
            r#"{{"type":"addFolder","parent":1,"title":"{}"}}"#,
            "a".repeat(MAX_TITLE_LEN + 1)
        );
        let long_url = format!(
            r#"{{"type":"edit","id":3,"title":"a","url":"https://a.test/{}"}}"#,
            "a".repeat(MAX_URL_LEN)
        );
        for json in [
            "",
            "null",
            r#"{"type":"query"}"#,
            r#"{"type":"tree","extra":1}"#,
            r#"{"type":"delete","ids":[]}"#,
            r#"{"type":"move","id":5,"parent":2,"index":-1}"#,
            r#"{"type":"addFolder","parent":"1","title":"x"}"#,
            &many_hosts,
            &long_host,
            &long_title,
            &long_url,
        ] {
            assert_eq!(parse(json), None, "{json}");
        }
        let too_many = format!(
            r#"{{"type":"delete","ids":[{}]}}"#,
            vec!["1"; MAX_DELETE + 1].join(",")
        );
        assert_eq!(parse(&too_many), None);
    }
}
