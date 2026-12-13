//! Site permissions (ADR 0015): what a page can ask for, and the user's answer for a site.

use serde::Serialize;

/// Something a page can ask permission for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    Camera,
    Microphone,
    Location,
    Notifications,
    ClipboardRead,
    /// More than one download started by the page without a click.
    MultipleDownloads,
    /// Motion and light sensors.
    Sensors,
    /// Editing files and folders on the computer (File System Access).
    FileEditing,
    LocalFonts,
    Midi,
    WindowManagement,
    Autoplay,
}

impl PermissionKind {
    pub const ALL: [Self; 12] = [
        Self::Camera,
        Self::Microphone,
        Self::Location,
        Self::Notifications,
        Self::ClipboardRead,
        Self::MultipleDownloads,
        Self::Sensors,
        Self::FileEditing,
        Self::LocalFonts,
        Self::Midi,
        Self::WindowManagement,
        Self::Autoplay,
    ];

    /// As stored in `drift.db` and sent to the settings page.
    pub fn key(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::Location => "location",
            Self::Notifications => "notifications",
            Self::ClipboardRead => "clipboard_read",
            Self::MultipleDownloads => "multiple_downloads",
            Self::Sensors => "sensors",
            Self::FileEditing => "file_editing",
            Self::LocalFonts => "local_fonts",
            Self::Midi => "midi",
            Self::WindowManagement => "window_management",
            Self::Autoplay => "autoplay",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// Short name for lists: "Camera".
    pub fn name(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::Microphone => "Microphone",
            Self::Location => "Location",
            Self::Notifications => "Notifications",
            Self::ClipboardRead => "Clipboard",
            Self::MultipleDownloads => "Automatic downloads",
            Self::Sensors => "Motion sensors",
            Self::FileEditing => "File editing",
            Self::LocalFonts => "Fonts",
            Self::Midi => "MIDI devices",
            Self::WindowManagement => "Window management",
            Self::Autoplay => "Autoplay",
        }
    }

    /// What the site wants to do, for the prompt: "Use your camera".
    pub fn request(self) -> &'static str {
        match self {
            Self::Camera => "Use your camera",
            Self::Microphone => "Use your microphone",
            Self::Location => "Know your location",
            Self::Notifications => "Show notifications",
            Self::ClipboardRead => "See text and images copied to the clipboard",
            Self::MultipleDownloads => "Download multiple files",
            Self::Sensors => "Use your motion sensors",
            Self::FileEditing => "Edit files on your computer",
            Self::LocalFonts => "Use the fonts on your computer",
            Self::Midi => "Control your MIDI devices",
            Self::WindowManagement => "Manage windows on all your displays",
            Self::Autoplay => "Play media automatically",
        }
    }
}

/// The user's answer for a site; no answer means the site has to ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionState {
    Allow,
    Block,
}

impl PermissionState {
    pub fn key(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Block => "block",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "allow" => Some(Self::Allow),
            "block" => Some(Self::Block),
            _ => None,
        }
    }
}

/// Permissions belong to an origin: `https://host` plus the port when it isn't the default.
/// `None` for addresses without one (`about:`, `data:`, `file:`).
pub fn origin_of(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "https" => "443",
        "http" => "80",
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    let (host, port) = match host_port.strip_prefix('[') {
        Some(v6) => {
            let (host, after) = v6.split_once(']')?;
            (format!("[{host}]"), after.strip_prefix(':'))
        }
        None => match host_port.split_once(':') {
            Some((host, port)) => (host.to_owned(), Some(port)),
            None => (host_port.to_owned(), None),
        },
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some(match port.filter(|p| !p.is_empty() && *p != default_port) {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// The origin as people read it: the host, with the port if there is one, and `http://` kept
/// so a site that isn't secure isn't mistaken for its `https` twin.
pub fn origin_label(origin: &str) -> &str {
    origin.strip_prefix("https://").unwrap_or(origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        for kind in PermissionKind::ALL {
            assert_eq!(PermissionKind::from_key(kind.key()), Some(kind));
        }
        assert_eq!(PermissionKind::from_key("teleport"), None);
        for state in [PermissionState::Allow, PermissionState::Block] {
            assert_eq!(PermissionState::from_key(state.key()), Some(state));
        }
    }

    #[test]
    fn origins() {
        assert_eq!(
            origin_of("https://Meet.Example.com/abc?x#y").as_deref(),
            Some("https://meet.example.com")
        );
        assert_eq!(
            origin_of("https://a.test:443/").as_deref(),
            Some("https://a.test")
        );
        assert_eq!(
            origin_of("http://localhost:8080/").as_deref(),
            Some("http://localhost:8080")
        );
        assert_eq!(
            origin_of("http://user:pw@a.test/").as_deref(),
            Some("http://a.test")
        );
        assert_eq!(
            origin_of("https://[::1]:9000/").as_deref(),
            Some("https://[::1]:9000")
        );
        assert_eq!(origin_of("about:blank"), None);
        assert_eq!(origin_of("file:///C:/a.html"), None);
        assert_eq!(origin_of("https:///"), None);
        assert_eq!(origin_label("https://a.test"), "a.test");
        assert_eq!(origin_label("http://a.test"), "http://a.test");
    }
}
