//! `drift://bookmarks`: the static page (`assets/pages/bookmarks.html`) and the JSON it is sent
//! (ADR 0011). Pure; the app posts the JSON to the page.

use std::{io, path::Path};

use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::{Map, Value, json};

use super::{history_page::base64, new_tab_page::write_if_changed};
use crate::services::bookmarks::{Bookmark, Snapshot};

const PAGE: &str = include_str!("../../assets/pages/bookmarks.html");
pub const FILE_NAME: &str = "bookmarks.html";

/// Writes the page into `folder` unless it is already up to date.
pub fn install(folder: &Path) -> io::Result<()> {
    write_if_changed(folder, FILE_NAME, PAGE)
}

/// The whole tree, or `unavailable` while bookmarks can't be read (no database). Built on the
/// UI thread after every change, so it is written straight from the snapshot, without an
/// intermediate `Value` tree (5 000 bookmarks: see the timing test).
pub fn tree_json(snapshot: Option<&Snapshot>) -> String {
    #[derive(Serialize)]
    #[serde(tag = "type", rename_all = "lowercase")]
    enum Message<'a> {
        Tree { bar: Node<'a>, other: Node<'a> },
        Unavailable,
    }
    let message = match snapshot {
        Some(s) => Message::Tree {
            bar: Node(&s.bar),
            other: Node(&s.other),
        },
        None => Message::Unavailable,
    };
    // Serializing strings and integers into a String can't fail.
    serde_json::to_string(&message).unwrap_or_default()
}

/// The address the user typed can't be bookmarked; nothing changed.
pub fn rejected_json() -> String {
    json!({ "type": "rejected" }).to_string()
}

/// The answer to icon request `id`: `data:` URLs by host.
pub fn icons_json(id: u64, icons: &[(String, Vec<u8>)]) -> String {
    let icons: Map<String, Value> = icons
        .iter()
        .map(|(host, png)| {
            let data = format!("data:image/png;base64,{}", base64(png));
            (host.clone(), Value::String(data))
        })
        .collect();
    json!({ "type": "icons", "id": id, "icons": icons }).to_string()
}

/// A page has `url`; a folder has `children` instead.
struct Node<'a>(&'a Bookmark);

impl Serialize for Node<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let b = self.0;
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("id", &b.id)?;
        map.serialize_entry("title", &b.title)?;
        match &b.url {
            Some(url) => map.serialize_entry("url", url)?,
            None => map.serialize_entry("children", &Children(&b.children))?,
        }
        map.end()
    }
}

struct Children<'a>(&'a [Bookmark]);

impl Serialize for Children<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(Node))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::bookmarks::{BAR, OTHER};

    fn folder(id: i64, title: &str, children: Vec<Bookmark>) -> Bookmark {
        Bookmark {
            id,
            title: title.into(),
            url: None,
            children,
        }
    }

    #[test]
    fn the_tree_keeps_order_and_marks_pages_by_their_address() {
        let page = Bookmark {
            id: 3,
            title: "A \"quoted\" <b>title</b>".into(),
            url: Some("https://a.test/".into()),
            children: Vec::new(),
        };
        let snapshot = Snapshot {
            bar: folder(BAR, "Bookmarks bar", vec![folder(4, "Work", vec![page])]),
            other: folder(OTHER, "Other bookmarks", Vec::new()),
            ..Snapshot::default()
        };
        let value: Value = serde_json::from_str(&tree_json(Some(&snapshot))).unwrap();
        assert_eq!(value["type"], "tree");
        assert_eq!(value["bar"]["id"], BAR);
        let work = &value["bar"]["children"][0];
        assert_eq!(work["title"], "Work");
        assert_eq!(work["children"][0]["title"], "A \"quoted\" <b>title</b>");
        assert_eq!(work["children"][0]["url"], "https://a.test/");
        assert!(work["children"][0].get("children").is_none());
        assert_eq!(value["other"]["children"], json!([]));
    }

    #[test]
    fn no_database_means_unavailable() {
        let value: Value = serde_json::from_str(&tree_json(None)).unwrap();
        assert_eq!(value["type"], "unavailable");
    }

    #[test]
    fn icons_become_data_urls() {
        let value: Value =
            serde_json::from_str(&icons_json(9, &[("a.test".into(), b"foo".to_vec())])).unwrap();
        assert_eq!(value["id"], 9);
        assert_eq!(value["icons"]["a.test"], "data:image/png;base64,Zm9v");
    }

    #[test]
    #[ignore = "timing; run by hand"]
    fn tree_json_timing_on_5_000_bookmarks() {
        let pages: Vec<Bookmark> = (0..5_000)
            .map(|i| Bookmark {
                id: i + 10,
                title: format!("Page {i} about topic {}", i % 37),
                url: Some(format!("https://site{}.test/page/{i}", i % 700)),
                children: Vec::new(),
            })
            .collect();
        let snapshot = Snapshot {
            bar: folder(BAR, "Bookmarks bar", pages),
            other: folder(OTHER, "Other bookmarks", Vec::new()),
            ..Snapshot::default()
        };
        let mut times: Vec<f64> = (0..30)
            .map(|_| {
                let started = std::time::Instant::now();
                let json = tree_json(Some(&snapshot));
                assert!(json.len() > 100_000);
                started.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "tree_json: median {:.2} ms, max {:.2} ms",
            times[15], times[29]
        );
    }
}
