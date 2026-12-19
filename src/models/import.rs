//! Browsers Drift can import bookmarks from (ADR 0021).

use serde::{Deserialize, Serialize};

/// A Chromium browser whose default profile keeps its bookmarks in a `Bookmarks` JSON file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportBrowser {
    Chrome,
    Edge,
}

impl ImportBrowser {
    pub const ALL: [Self; 2] = [Self::Chrome, Self::Edge];

    /// The browser's name, as the folder of imported bookmarks says it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Chrome => "Chrome",
            Self::Edge => "Edge",
        }
    }

    /// Its `User Data` folder, under `%LOCALAPPDATA%`.
    pub fn user_data(self) -> &'static str {
        match self {
            Self::Chrome => r"Google\Chrome\User Data",
            Self::Edge => r"Microsoft\Edge\User Data",
        }
    }
}
