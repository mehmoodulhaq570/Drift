//! Downloads as the engine reports them and the downloads list shows them (ADR 0014).

use serde::Serialize;

/// A download in this run of Drift, numbered by the engine from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct DownloadId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    InProgress,
    /// Paused by the user; can be resumed.
    Paused,
    /// Stopped by an error. `can_resume` on the download says whether it can go on.
    Failed,
    Completed,
    Cancelled,
}

impl DownloadState {
    /// Still running or able to go on: protects the tab that started it.
    pub fn is_active(self) -> bool {
        matches!(self, Self::InProgress | Self::Paused)
    }

    /// As stored in `downloads.state`.
    pub fn code(self) -> i64 {
        match self {
            Self::InProgress => 0,
            Self::Paused => 1,
            Self::Failed => 2,
            Self::Completed => 3,
            Self::Cancelled => 4,
        }
    }

    pub fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => Self::InProgress,
            1 => Self::Paused,
            2 => Self::Failed,
            3 => Self::Completed,
            4 => Self::Cancelled,
            _ => return None,
        })
    }
}

/// Why a download stopped, in words for the downloads list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadError {
    Network,
    Server,
    /// The disk is full.
    NoSpace,
    /// The file couldn't be written (access denied, name too long, path missing).
    File,
    /// Blocked as dangerous or by policy.
    Blocked,
    /// Drift closed or the engine stopped before it finished.
    Shutdown,
    Other,
}

impl DownloadError {
    pub fn code(self) -> i64 {
        match self {
            Self::Network => 1,
            Self::Server => 2,
            Self::NoSpace => 3,
            Self::File => 4,
            Self::Blocked => 5,
            Self::Shutdown => 6,
            Self::Other => 7,
        }
    }

    pub fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            1 => Self::Network,
            2 => Self::Server,
            3 => Self::NoSpace,
            4 => Self::File,
            5 => Self::Blocked,
            6 => Self::Shutdown,
            7 => Self::Other,
            _ => return None,
        })
    }
}

/// The file name shown for a download: the last part of its path.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// File types that can run code when opened. Downloads of these are saved under a temporary
/// name until the user keeps them (ADR 0016).
const DANGEROUS: &[&str] = &[
    "ad",
    "ade",
    "adp",
    "app",
    "appinstaller",
    "application",
    "appref-ms",
    "appx",
    "appxbundle",
    "bas",
    "bat",
    "chm",
    "cmd",
    "com",
    "cpl",
    "crt",
    "diagcab",
    "dll",
    "exe",
    "gadget",
    "hlp",
    "hta",
    "inf",
    "ins",
    "isp",
    "jar",
    "js",
    "jse",
    "lnk",
    "mde",
    "msc",
    "msh",
    "msi",
    "msix",
    "msixbundle",
    "msp",
    "mst",
    "ocx",
    "pif",
    "pl",
    "ps1",
    "ps1xml",
    "ps2",
    "psc1",
    "psm1",
    "py",
    "pyw",
    "reg",
    "scf",
    "scr",
    "sct",
    "settingcontent-ms",
    "shb",
    "shs",
    "sys",
    "url",
    "vb",
    "vbe",
    "vbs",
    "vhd",
    "vhdx",
    "ws",
    "wsc",
    "wsf",
    "wsh",
    "xbap",
    "xll",
];

/// Whether a file with this name can run code when opened (by its extension, case ignored).
/// Trailing dots and spaces, which Windows drops, don't hide the extension.
pub fn is_dangerous(name: &str) -> bool {
    let name = name.trim_end_matches(['.', ' ']);
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| DANGEROUS.iter().any(|d| d.eq_ignore_ascii_case(ext.trim())))
}

/// Where a dangerous download is saved until it is kept: `Unconfirmed 123456.download` next to
/// where it belongs. `seed` makes the name unlikely to exist already.
pub fn unconfirmed_path(path: &str, seed: u64) -> String {
    let folder = path.len() - file_name(path).len();
    format!(
        "{}Unconfirmed {:06}.download",
        &path[..folder],
        seed % 1_000_000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangerous_types() {
        for name in [
            "setup.exe",
            "SETUP.EXE",
            "a.tar.ps1",
            "x.msi",
            "run.bat. ",
            "link.url",
        ] {
            assert!(is_dangerous(name), "{name}");
        }
        for name in [
            "report.pdf",
            "photo.jpg",
            "exe",
            "archive.zip",
            "notes.txt",
            "x.exe.txt",
        ] {
            assert!(!is_dangerous(name), "{name}");
        }
        assert_eq!(
            unconfirmed_path(r"C:\Downloads\setup.exe", 1_234_567),
            r"C:\Downloads\Unconfirmed 234567.download"
        );
        assert_eq!(
            unconfirmed_path("setup.exe", 5),
            "Unconfirmed 000005.download"
        );
    }

    #[test]
    fn codes_round_trip() {
        for state in [
            DownloadState::InProgress,
            DownloadState::Paused,
            DownloadState::Failed,
            DownloadState::Completed,
            DownloadState::Cancelled,
        ] {
            assert_eq!(DownloadState::from_code(state.code()), Some(state));
        }
        for error in [
            DownloadError::Network,
            DownloadError::Server,
            DownloadError::NoSpace,
            DownloadError::File,
            DownloadError::Blocked,
            DownloadError::Shutdown,
            DownloadError::Other,
        ] {
            assert_eq!(DownloadError::from_code(error.code()), Some(error));
        }
        assert_eq!(DownloadState::from_code(9), None);
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name(r"C:\Users\a\Downloads\report.pdf"), "report.pdf");
        assert_eq!(file_name("report.pdf"), "report.pdf");
    }
}
