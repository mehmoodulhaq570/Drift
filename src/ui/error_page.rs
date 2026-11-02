//! Drift-styled error pages shown in place of failed or crashed pages.

use crate::models::NavError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorPage {
    Network(NavError),
    Crashed,
    Unresponsive,
}

impl ErrorPage {
    fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::Network(NavError::Offline) => (
                "You're offline",
                "Check your network connection, then try again.",
            ),
            Self::Network(NavError::NameNotResolved) => (
                "Can't find this site",
                "The address couldn't be found. Check it for typos.",
            ),
            Self::Network(NavError::CannotConnect) => (
                "Can't reach this page",
                "The site didn't respond or refused the connection.",
            ),
            Self::Network(NavError::Timeout) => (
                "This page took too long to respond",
                "The site may be busy or down. Try again in a moment.",
            ),
            Self::Network(NavError::Certificate) => (
                "Your connection isn't private",
                "The site's security certificate isn't valid, so Drift stopped loading it.",
            ),
            Self::Network(NavError::Other) => {
                ("Something went wrong", "Drift couldn't load this page.")
            }
            Self::Crashed => (
                "This page crashed",
                "Something went wrong while displaying this page.",
            ),
            Self::Unresponsive => (
                "This page isn't responding",
                "It may be busy running a script. Reload to start it again.",
            ),
        }
    }
}

/// Renders a self-contained HTML error page. `url` is the page that failed; it is only made
/// into a "Try again" link when it is an http(s) or file URL.
pub fn render(page: ErrorPage, url: &str) -> String {
    let (title, detail) = page.text();
    let shown_url = escape(url);
    let retry = if is_retryable(url) {
        format!(r#"<a class="btn" href="{shown_url}">Try again</a>"#)
    } else {
        String::new()
    };
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title}</title>
<style>
:root {{ color-scheme: light dark; --bg:#FFFFFF; --text:#16171A; --muted:#5A5E66; --accent:#5B5BF0; --on-accent:#FFFFFF; --chip:#F0F1F3; }}
@media (prefers-color-scheme: dark) {{ :root {{ --bg:#16171A; --text:#F3F4F6; --muted:#A6ABB3; --accent:#8E8EFF; --on-accent:#16171A; --chip:#2A2C31; }} }}
html, body {{ height: 100%; margin: 0; }}
body {{ background: var(--bg); color: var(--text); font: 14px/1.5 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; display: grid; place-items: center; }}
main {{ max-width: 520px; padding: 32px; }}
svg {{ display: block; margin-bottom: 20px; }}
h1 {{ font: 600 26px/1.25 "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif; margin: 0 0 8px; }}
p {{ margin: 0 0 16px; color: var(--muted); }}
.url {{ display: inline-block; padding: 4px 10px; border-radius: 13px; background: var(--chip); color: var(--text); font-size: 13px; word-break: break-all; }}
.btn {{ display: inline-block; margin-top: 8px; padding: 8px 18px; border-radius: 18px; background: var(--accent); color: var(--on-accent); text-decoration: none; font-weight: 600; }}
.btn:focus-visible {{ outline: 2px solid var(--accent); outline-offset: 3px; }}
</style>
</head>
<body>
<main>
<svg width="48" height="48" viewBox="0 0 32 32" aria-hidden="true"><rect width="32" height="32" rx="9" fill="#5B5BF0"/><path d="M13 8.5H16.5A7.5 7.5 0 0 1 16.5 23.5H13Z" fill="none" stroke="#FFFFFF" stroke-width="2.6" stroke-linejoin="round"/><path d="M6 12.5H9.5M4.5 16H9.5M6 19.5H9.5" stroke="#FFFFFF" stroke-opacity="0.6" stroke-width="2" stroke-linecap="round"/></svg>
<h1>{title}</h1>
<p>{detail}</p>
<p><span class="url">{shown_url}</span></p>
{retry}
</main>
</body>
</html>"##
    )
}

fn is_retryable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["http://", "https://", "file:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_title_and_retry_link() {
        let html = render(
            ErrorPage::Network(NavError::NameNotResolved),
            "https://nope.invalid/",
        );
        assert!(html.contains("<h1>Can't find this site</h1>"));
        assert!(html.contains(r#"href="https://nope.invalid/""#));
    }

    #[test]
    fn escapes_the_url_everywhere() {
        let html = render(
            ErrorPage::Crashed,
            r#"https://x.test/?q="><script>alert(1)</script>"#,
        );
        assert!(!html.contains("<script>"));
        assert!(html.contains("&quot;&gt;&lt;script&gt;"));
    }

    #[test]
    fn no_retry_link_for_non_web_urls() {
        let html = render(ErrorPage::Unresponsive, "javascript:alert(1)");
        assert!(!html.contains("Try again"));
    }
}
