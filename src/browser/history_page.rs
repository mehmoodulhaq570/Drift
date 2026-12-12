//! What `drift://history` may ask of Drift (ADR 0009). The page's messages are parsed into a
//! closed set of requests with bounded sizes; anything else is ignored.

use serde::Deserialize;

use crate::services::history::{Cursor, HistoryQuery};

/// Rows per page of results; the page asks for more as it scrolls.
pub const PAGE_SIZE: u32 = 100;
/// Longer search text is cut (it's typed by hand).
const MAX_SEARCH_CHARS: usize = 200;
/// One delete covers at most this many visits (the page sends what's selected).
const MAX_DELETE: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageRequest {
    /// `id` is echoed in the reply so the page can drop answers to older searches.
    Query {
        id: u64,
        query: HistoryQuery,
    },
    Delete {
        id: u64,
        visits: Vec<i64>,
    },
    /// Open a history entry the page can't link to itself (`file://`; web pages may not open
    /// local files).
    Open {
        url: String,
        new_tab: bool,
    },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Message {
    Query {
        id: u64,
        text: String,
        after: Option<RawCursor>,
    },
    Delete {
        id: u64,
        visits: Vec<i64>,
    },
    Open {
        url: String,
        #[serde(rename = "newTab")]
        new_tab: bool,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCursor {
    time: i64,
    visit: i64,
}

/// The request in `json`, or `None` if it isn't one this page may make.
pub fn parse(json: &str) -> Option<PageRequest> {
    Some(match serde_json::from_str::<Message>(json).ok()? {
        Message::Query { id, text, after } => PageRequest::Query {
            id,
            query: HistoryQuery {
                text: text.chars().take(MAX_SEARCH_CHARS).collect(),
                after: after.map(|c| Cursor {
                    time: c.time,
                    visit: c.visit,
                }),
                limit: PAGE_SIZE,
            },
        },
        Message::Delete { id, visits } if visits.len() <= MAX_DELETE => {
            PageRequest::Delete { id, visits }
        }
        Message::Delete { .. } => return None,
        Message::Open { url, new_tab } => PageRequest::Open { url, new_tab },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_three_requests() {
        assert_eq!(
            parse(r#"{"type":"query","id":3,"text":"rust","after":{"time":10,"visit":2}}"#),
            Some(PageRequest::Query {
                id: 3,
                query: HistoryQuery {
                    text: "rust".into(),
                    after: Some(Cursor { time: 10, visit: 2 }),
                    limit: PAGE_SIZE,
                },
            })
        );
        assert_eq!(
            parse(r#"{"type":"delete","id":4,"visits":[1,2]}"#),
            Some(PageRequest::Delete {
                id: 4,
                visits: vec![1, 2],
            })
        );
        assert_eq!(
            parse(r#"{"type":"open","url":"file:///C:/a.html","newTab":true}"#),
            Some(PageRequest::Open {
                url: "file:///C:/a.html".into(),
                new_tab: true,
            })
        );
    }

    #[test]
    fn rejects_anything_else() {
        for json in [
            "",
            "null",
            r#""query""#,
            r#"{"type":"clear"}"#,
            r#"{"type":"query","id":1}"#,
            r#"{"type":"query","id":1,"text":"","after":null,"limit":100000}"#,
            r#"{"type":"delete","id":-1,"visits":[]}"#,
        ] {
            assert_eq!(parse(json), None, "{json}");
        }
        let many = format!(
            r#"{{"type":"delete","id":1,"visits":[{}]}}"#,
            vec!["1"; MAX_DELETE + 1].join(",")
        );
        assert_eq!(parse(&many), None);
    }

    #[test]
    fn long_search_text_is_cut() {
        let json = format!(
            r#"{{"type":"query","id":1,"text":"{}","after":null}}"#,
            "é".repeat(500)
        );
        let Some(PageRequest::Query { query, .. }) = parse(&json) else {
            panic!("a query");
        };
        assert_eq!(query.text.chars().count(), MAX_SEARCH_CHARS);
    }
}
