//! Plain data types shared across layers. Nothing here touches Windows or WebView2.

mod download;
mod geometry;
mod ids;
mod keys;
mod navigation;
mod preferences;
mod process;
mod resource;
mod session;
pub mod zoom;

pub use download::{DownloadError, DownloadId, DownloadState, file_name};
pub use geometry::{Color, Rect, RectF};
pub use ids::TabId;
pub use keys::{KeyChord, KeyDisposition};
pub use navigation::{LoadOutcome, NavError, VisitSource};
pub use preferences::{SearchProvider, Startup, Theme};
pub use process::{EngineProcess, ProcessKind};
pub use resource::{ResourceMode, ResourcePreferences, url_host};
pub use session::{Session, SessionTab};
