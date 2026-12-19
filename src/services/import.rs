//! Bookmarks from Chrome and Edge (ADR 0021). Chromium browsers keep a profile's bookmarks in
//! `<User Data>\Default\Bookmarks`, a JSON file. Read on the service worker; [`parse`] is pure.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use tracing::{debug, warn};

use crate::{models::ImportBrowser, services::history::recordable_url};

/// Bigger files are not read. Chrome's own file for 10 000 bookmarks is about 3 MB.
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Pages after this many are left out.
pub const MAX_PAGES: usize = 100_000;
/// Folders nested deeper are left out (the bookmarks snapshot stops at 64).
const MAX_DEPTH: usize = 32;

/// A bookmark to import: a page, or a folder with its contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Page { title: String, url: String },
    Folder { title: String, children: Vec<Item> },
}

/// A profile's bookmarks, under the three roots Chromium has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub bar: Vec<Item>,
    pub other: Vec<Item>,
    /// "Mobile bookmarks", synced from a phone.
    pub mobile: Vec<Item>,
    /// Pages in all three, counted once per bookmark.
    pub pages: usize,
}

/// The `Bookmarks` file of `browser`'s default profile.
pub fn bookmarks_file(local_app_data: &Path, browser: ImportBrowser) -> PathBuf {
    local_app_data
        .join(browser.user_data())
        .join("Default")
        .join("Bookmarks")
}

/// The bookmarks in `path`; `None` if the file is missing, too big or not bookmarks (logged).
pub fn read(path: &Path) -> Option<Imported> {
    let text = match fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_FILE_BYTES => {
            warn!(bytes = meta.len(), "bookmarks file to import is too big");
            return None;
        }
        Ok(_) => fs::read_to_string(path),
        Err(e) => Err(e),
    };
    match text {
        Ok(text) => {
            let parsed = parse(&text);
            if parsed.is_none() {
                warn!("bookmarks file to import isn't valid");
            }
            parsed
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            debug!("no bookmarks file to import");
            None
        }
        Err(e) => {
            warn!(error = %e, "couldn't read the bookmarks file to import");
            None
        }
    }
}

#[derive(Deserialize)]
struct File {
    roots: Roots,
}

#[derive(Deserialize)]
struct Roots {
    bookmark_bar: Option<Node>,
    other: Option<Node>,
    synced: Option<Node>,
}

/// Fields Drift doesn't use (ids, dates, guids) are ignored.
#[derive(Deserialize)]
struct Node {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    name: String,
    url: Option<String>,
    #[serde(default)]
    children: Vec<Node>,
}

/// The bookmarks in a Chromium `Bookmarks` file. Pages Drift can't bookmark (`javascript:`
/// bookmarklets, `chrome://` pages) are left out; addresses are cleaned as for any bookmark.
pub fn parse(json: &str) -> Option<Imported> {
    let file: File = serde_json::from_str(json).ok()?;
    let mut pages = 0;
    let mut root = |node: Option<Node>| {
        node.map(|n| convert(n.children, 0, &mut pages))
            .unwrap_or_default()
    };
    let bar = root(file.roots.bookmark_bar);
    let other = root(file.roots.other);
    let mobile = root(file.roots.synced);
    Some(Imported {
        bar,
        other,
        mobile,
        pages,
    })
}

fn convert(nodes: Vec<Node>, depth: usize, pages: &mut usize) -> Vec<Item> {
    let mut items = Vec::new();
    for node in nodes {
        match node.kind.as_str() {
            "url" if *pages < MAX_PAGES => {
                if let Some(url) = node.url.as_deref().and_then(recordable_url) {
                    *pages += 1;
                    items.push(Item::Page {
                        title: node.name,
                        url,
                    });
                }
            }
            "folder" if depth < MAX_DEPTH => items.push(Item::Folder {
                title: node.name,
                children: convert(node.children, depth + 1, pages),
            }),
            _ => {}
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(title: &str, url: &str) -> Item {
        Item::Page {
            title: title.into(),
            url: url.into(),
        }
    }

    // Shaped like Chrome's file (fields trimmed; unknown ones must be ignored).
    const CHROME: &str = r#"{
      "checksum": "0f1e", "version": 1,
      "roots": {
        "bookmark_bar": { "type": "folder", "name": "Bookmarks bar", "id": "1", "children": [
          { "type": "url", "name": "GitHub", "url": "https://github.com/", "date_added": "1" },
          { "type": "folder", "name": "Work", "children": [
            { "type": "url", "name": "Docs", "url": "https://docs.rs/" },
            { "type": "url", "name": "Bookmarklet", "url": "javascript:alert(1)" }
          ] }
        ] },
        "other": { "type": "folder", "name": "Other bookmarks", "children": [
          { "type": "url", "name": "Settings", "url": "chrome://settings/" },
          { "type": "url", "name": "Example", "url": "https://user:pw@example.com/a" }
        ] },
        "synced": { "type": "folder", "name": "Mobile bookmarks", "children": [] }
      }
    }"#;

    #[test]
    fn reads_the_three_roots_and_leaves_out_what_cant_be_bookmarked() {
        let imported = parse(CHROME).unwrap();
        assert_eq!(
            imported.bar,
            [
                page("GitHub", "https://github.com/"),
                Item::Folder {
                    title: "Work".into(),
                    children: vec![page("Docs", "https://docs.rs/")],
                },
            ]
        );
        assert_eq!(imported.other, [page("Example", "https://example.com/a")]);
        assert!(imported.mobile.is_empty());
        assert_eq!(imported.pages, 3);
    }

    #[test]
    fn missing_roots_are_empty_and_other_json_is_refused() {
        let imported = parse(r#"{"roots": {}}"#).unwrap();
        assert_eq!(imported, Imported::default());
        assert_eq!(parse("{}"), None);
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"roots": {"other": {"children": 5}}}"#), None);
    }

    #[test]
    fn deep_folders_are_cut_off() {
        let mut json = String::from(r#"{"type":"url","name":"deep","url":"https://deep.test/"}"#);
        for _ in 0..MAX_DEPTH + 5 {
            json = format!(r#"{{"type":"folder","name":"f","children":[{json}]}}"#);
        }
        let file = format!(r#"{{"roots":{{"other":{{"children":[{json}]}}}}}}"#);
        let imported = parse(&file).unwrap();
        assert_eq!(imported.pages, 0);
        let mut depth = 0;
        let mut items = &imported.other;
        while let Some(Item::Folder { children, .. }) = items.first() {
            depth += 1;
            items = children;
        }
        assert_eq!(depth, MAX_DEPTH);
    }

    #[test]
    fn files_live_in_each_browsers_default_profile() {
        let base = Path::new(r"C:\Users\a\AppData\Local");
        assert_eq!(
            bookmarks_file(base, ImportBrowser::Edge),
            PathBuf::from(r"C:\Users\a\AppData\Local\Microsoft\Edge\User Data\Default\Bookmarks")
        );
        assert_eq!(
            bookmarks_file(base, ImportBrowser::Chrome),
            PathBuf::from(r"C:\Users\a\AppData\Local\Google\Chrome\User Data\Default\Bookmarks")
        );
    }

    #[test]
    fn a_missing_file_reads_as_none() {
        assert_eq!(read(Path::new(r"C:\no-such-folder\Bookmarks")), None);
    }
}
