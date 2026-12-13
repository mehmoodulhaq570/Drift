//! The local new-tab page ("Where to next?"). Embedded in the binary and written to
//! `%LOCALAPPDATA%\Drift\pages`, which the engine serves as `https://drift.internal/`.

use std::{io, path::Path};

const TEMPLATE: &str = include_str!("../../assets/pages/newtab.html");
pub const FILE_NAME: &str = "newtab.html";

/// Shown on the new-tab page of an InPrivate window (ADR 0018).
const IN_PRIVATE_NOTE: &str = "<p class=\"private-note\"><strong>InPrivate window.</strong> \
Drift doesn't save your history, cookies or site data from this window once you close it. \
Downloads and bookmarks are kept.</p>";

/// The page with the search engine's URL template (`{query}` placeholder) filled in, and the
/// InPrivate note if `in_private`.
pub fn render(search_template: &str, in_private: bool) -> String {
    TEMPLATE
        .replace("{{SEARCH_TEMPLATE}}", &js_string_content(search_template))
        .replace(
            "{{IN_PRIVATE_NOTE}}",
            if in_private { IN_PRIVATE_NOTE } else { "" },
        )
}

/// Writes the page into `folder` unless it is already up to date.
pub fn install(folder: &Path, html: &str) -> io::Result<()> {
    write_if_changed(folder, FILE_NAME, html)
}

/// Writes an internal page into `folder` unless the file already has these contents.
pub fn write_if_changed(folder: &Path, file_name: &str, contents: &str) -> io::Result<()> {
    let path = folder.join(file_name);
    if std::fs::read_to_string(&path).is_ok_and(|current| current == contents) {
        return Ok(());
    }
    std::fs::create_dir_all(folder)?;
    std::fs::write(path, contents)
}

/// Escapes text for use inside a double-quoted JavaScript string in an HTML `<script>`.
fn js_string_content(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '<' => out.push_str("\\u003C"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_the_search_template() {
        let html = render("https://www.google.com/search?q={query}", false);
        assert!(html.contains(r#"const SEARCH = "https://www.google.com/search?q={query}";"#));
        assert!(!html.contains("{{SEARCH_TEMPLATE}}"));
        assert!(!html.contains("{{IN_PRIVATE_NOTE}}"));
        assert!(!html.contains("InPrivate window."));
        assert!(html.contains("Where to next?"));
        let private = render("https://www.google.com/search?q={query}", true);
        assert!(private.contains("<strong>InPrivate window.</strong>"));
    }

    #[test]
    fn template_cannot_break_out_of_the_script() {
        let html = render(
            r#"https://x.test/?q={query}"</script><script>alert(1)//"#,
            false,
        );
        assert!(!html.contains("</script><script>alert"));
        assert!(html.contains(r#"\"\u003C/script>"#));
    }

    #[test]
    fn install_writes_once_and_skips_unchanged() {
        let dir = std::env::temp_dir().join(format!("drift-ntp-test-{}", std::process::id()));
        install(&dir, "one").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(FILE_NAME)).unwrap(), "one");
        install(&dir, "one").unwrap();
        install(&dir, "two").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(FILE_NAME)).unwrap(), "two");
        let _ = std::fs::remove_dir_all(dir);
    }
}
