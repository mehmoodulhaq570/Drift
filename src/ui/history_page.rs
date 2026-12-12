//! `drift://history`: the static page (`assets/pages/history.html`) and the JSON it receives
//! in answer to its requests (ADR 0009). Pure; the app posts the JSON to the page.

use std::{io, path::Path};

use serde_json::{Map, Value, json};

use super::new_tab_page::write_if_changed;
use crate::{
    models::url_host,
    services::worker::{HistoryReply, Reply},
};

const PAGE: &str = include_str!("../../assets/pages/history.html");
pub const FILE_NAME: &str = "history.html";

/// Writes the page into `folder` unless it is already up to date.
pub fn install(folder: &Path) -> io::Result<()> {
    write_if_changed(folder, FILE_NAME, PAGE)
}

/// The message for the page that sent the request `reply` answers.
pub fn reply_json(reply: &Reply) -> String {
    let id = reply.to.request;
    let value = match &reply.reply {
        HistoryReply::Page(page) => {
            let visits: Vec<Value> = page
                .visits
                .iter()
                .map(|v| {
                    json!({
                        "visit": v.visit,
                        "time": v.time,
                        "url": v.url,
                        "title": v.title,
                        "host": url_host(&v.url),
                    })
                })
                .collect();
            let icons: Map<String, Value> = page
                .icons
                .iter()
                .map(|(host, png)| {
                    let data = format!("data:image/png;base64,{}", base64(png));
                    (host.clone(), Value::String(data))
                })
                .collect();
            json!({ "type": "results", "id": id, "visits": visits, "icons": icons, "more": page.more })
        }
        HistoryReply::Deleted(count) => json!({ "type": "deleted", "id": id, "count": count }),
        HistoryReply::Failed => json!({ "type": "failed", "id": id }),
    };
    value.to_string()
}

/// Standard base64 with padding (RFC 4648), for icons as `data:` URLs.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        models::TabId,
        services::{
            history::{HistoryPage, VisitRow},
            worker::ReplyTo,
        },
    };

    fn reply(reply: HistoryReply) -> Reply {
        Reply {
            to: ReplyTo {
                tab: TabId(1),
                request: 9,
            },
            reply,
        }
    }

    #[test]
    fn base64_matches_rfc_4648() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected);
        }
    }

    #[test]
    fn results_carry_visits_hosts_and_icons() {
        let page = HistoryPage {
            visits: vec![VisitRow {
                visit: 3,
                time: 1_700_000_000_000,
                url: "https://www.example.com/a".into(),
                title: "A \"quoted\" <title>".into(),
            }],
            icons: vec![("www.example.com".into(), b"foo".to_vec())],
            more: true,
        };
        let value: Value =
            serde_json::from_str(&reply_json(&reply(HistoryReply::Page(page)))).unwrap();
        assert_eq!(value["type"], "results");
        assert_eq!(value["id"], 9);
        assert_eq!(value["more"], true);
        assert_eq!(value["visits"][0]["host"], "www.example.com");
        assert_eq!(value["visits"][0]["title"], "A \"quoted\" <title>");
        assert_eq!(
            value["icons"]["www.example.com"],
            "data:image/png;base64,Zm9v"
        );
    }

    #[test]
    fn deletes_and_failures_are_reported() {
        let deleted: Value =
            serde_json::from_str(&reply_json(&reply(HistoryReply::Deleted(2)))).unwrap();
        assert_eq!(deleted, json!({ "type": "deleted", "id": 9, "count": 2 }));
        let failed: Value =
            serde_json::from_str(&reply_json(&reply(HistoryReply::Failed))).unwrap();
        assert_eq!(failed, json!({ "type": "failed", "id": 9 }));
    }
}
